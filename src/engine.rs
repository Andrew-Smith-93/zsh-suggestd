use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::categories::{
    category_by_index, category_color, curated_description, essential_rank, produces_pipe_stdout,
    safety_warning, PIPE_RECIPES, RECIPES,
};
use crate::curated_specs::{curated_flag_rank, curated_subcmd_rank, supplement_flags};
use crate::index::CommandIndex;
use crate::lexer::{self, ParsedContext};
use crate::model::{
    deserialize_cmd_spec, sanitize_field, serialize_cmd_spec, CandidateKind, CmdSpec, FlagSpec,
    QueryItem, SubcmdSpec,
};
use crate::parsers::{fish_comp, help_text, man_page, zsh_comp};
use crate::providers;
use crate::server::{current_uid, ensure_secure_dir};

static CACHE_TMP_SEQ: AtomicU64 = AtomicU64::new(1);
const MAX_CACHE_FILE_BYTES: u64 = 1_048_576;

fn resolve_secure_cache_dir(home_opt: Option<&str>, uid: u32) -> PathBuf {
    if let Some(home) = home_opt.map(str::trim).filter(|h| !h.is_empty()) {
        let base_cache = PathBuf::from(home).join(".cache");
        if fs::create_dir_all(&base_cache).is_ok() {
            let app_dir = base_cache.join("zsh-suggestd");
            let v1_dir = app_dir.join("v1");
            if ensure_secure_dir(&app_dir, uid).is_ok() && ensure_secure_dir(&v1_dir, uid).is_ok() {
                return v1_dir;
            }
        }
    }
    let rt_dir = PathBuf::from(format!("/tmp/zsh-suggestd-{uid}"));
    let cache_root = rt_dir.join("cache");
    let v1_dir = cache_root.join("v1");
    let _ = ensure_secure_dir(&rt_dir, uid);
    let _ = ensure_secure_dir(&cache_root, uid);
    let _ = ensure_secure_dir(&v1_dir, uid);
    v1_dir
}

fn read_secure_cache_file(path: &Path, uid: u32) -> Option<String> {
    let smeta = fs::symlink_metadata(path).ok()?;
    if smeta.file_type().is_symlink()
        || !smeta.is_file()
        || smeta.uid() != uid
        || (smeta.mode() & 0o022) != 0
    {
        return None;
    }
    let file = fs::File::open(path).ok()?;
    let fmeta = file.metadata().ok()?;
    if !fmeta.is_file() || fmeta.uid() != uid || fmeta.len() > MAX_CACHE_FILE_BYTES {
        return None;
    }
    let mut text = String::new();
    file.take(MAX_CACHE_FILE_BYTES).read_to_string(&mut text).ok()?;
    Some(text)
}

fn write_secure_cache_file(cache_dir: &Path, key: &str, data: &str) {
    let seq = CACHE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let fname = safe_cache_filename(key);
    let cache_file = cache_dir.join(&fname);
    let tmp_file = cache_dir.join(format!(".tmp-{fname}-{}-{seq}", std::process::id()));
    let Ok(mut f) = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp_file)
    else {
        return;
    };
    if f.write_all(data.as_bytes()).is_ok() && f.flush().is_ok() {
        drop(f);
        if fs::rename(&tmp_file, &cache_file).is_err() {
            let _ = fs::remove_file(&tmp_file);
        }
    } else {
        drop(f);
        let _ = fs::remove_file(&tmp_file);
    }
}

struct BuilderSnapshot {
    is_wrapper: bool,
    cmd_str: Option<String>,
    has_args: bool,
    active_flags: Vec<FlagSpec>,
    unused_flag_count: usize,
    subcmd_count: usize,
    targets: Vec<QueryItem>,
    can_pipe_or_redir: bool,
    has_redir: bool,
    pending_kind: &'static str,
    pending_flag: String,
    pending_hint: String,
    pending_desc: String,
}

fn recipe_available(idx: &CommandIndex, cmd_tpl: &str) -> bool {
    let mut toks = cmd_tpl.split_whitespace();
    let Some(mut first) = toks.next() else {
        return false;
    };
    if first == "sudo" {
        first = toks.next().unwrap_or("sudo");
    }
    idx.commands.contains_key(first)
}

pub struct SuggestEngine {
    pub index: RwLock<CommandIndex>,
    spec_cache: RwLock<HashMap<String, Arc<CmdSpec>>>,
    negative_cache: RwLock<HashMap<String, Instant>>,
    cache_dir: PathBuf,
    pub started_at: Instant,
}

fn cache_key(cmd: &str, subcmd: Option<&str>) -> String {
    match subcmd {
        Some(sub) => format!("{cmd}__{sub}"),
        None => cmd.to_string(),
    }
}

fn safe_cache_filename(key: &str) -> String {
    let mut out = String::with_capacity(key.len() + 4);
    for c in key.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
            out.push(c);
        } else {
            out.push('_');
        }
    }
    out.push_str(".tsv");
    out
}

fn is_meta_flag(fl: &FlagSpec) -> bool {
    matches!(fl.long.as_deref(), Some("--help" | "--version" | "--usage"))
        || (fl.long.is_none() && matches!(fl.short.as_deref(), Some("-h" | "-V" | "-?")))
}

fn merge_flag_into(dst: &mut FlagSpec, src: FlagSpec) {
    if dst.short.is_none() && src.short.is_some() {
        dst.short = src.short;
    }
    if dst.long.is_none() && src.long.is_some() {
        dst.long = src.long;
    }
    if dst.arg_hint.is_none() && src.arg_hint.is_some() {
        dst.arg_hint = src.arg_hint;
    }
    if dst.values.is_empty() && !src.values.is_empty() {
        dst.values = src.values;
    }
    let dst_generic = dst.desc.is_empty() || dst.desc == "documented option";
    let src_generic = src.desc.is_empty() || src.desc == "documented option";
    if (src.source == "curated" && !src.desc.is_empty())
        || (dst_generic && !src_generic)
        || (dst.source != "curated" && !src_generic && src.desc.len() > dst.desc.len() + 12 && dst.desc.len() < 20)
    {
        dst.desc = src.desc;
        if src.source == "curated" {
            dst.source = src.source;
        }
    }
}

pub fn merge_flags(sources: Vec<FlagSpec>) -> Vec<FlagSpec> {
    let mut out: Vec<FlagSpec> = Vec::new();
    let mut by_long: HashMap<String, usize> = HashMap::new();
    let mut by_short: HashMap<String, usize> = HashMap::new();

    for fl in sources {
        if fl.short.is_none() && fl.long.is_none() {
            continue;
        }
        let existing_idx = fl
            .long
            .as_ref()
            .and_then(|lg| by_long.get(lg).copied())
            .or_else(|| fl.short.as_ref().and_then(|sh| by_short.get(sh).copied()));

        if let Some(idx) = existing_idx {
            merge_flag_into(&mut out[idx], fl);
            if let Some(sh) = &out[idx].short {
                by_short.entry(sh.clone()).or_insert(idx);
            }
            if let Some(lg) = &out[idx].long {
                by_long.entry(lg.clone()).or_insert(idx);
            }
        } else {
            let idx = out.len();
            if let Some(sh) = &fl.short {
                by_short.insert(sh.clone(), idx);
            }
            if let Some(lg) = &fl.long {
                by_long.insert(lg.clone(), idx);
            }
            out.push(fl);
        }
    }

    out
}

pub fn merge_subcommands(sources: Vec<SubcmdSpec>) -> Vec<SubcmdSpec> {
    let mut out: Vec<SubcmdSpec> = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for sc in sources {
        if let Some(&idx) = seen.get(&sc.name) {
            if out[idx].desc.is_empty() && !sc.desc.is_empty() {
                out[idx].desc = sc.desc;
            }
        } else {
            seen.insert(sc.name.clone(), out.len());
            out.push(sc);
        }
    }
    out
}

fn find_active_subcommand(args: &[String], top_spec: &CmdSpec) -> Option<String> {
    if top_spec.subcommands.is_empty() {
        return None;
    }
    let mut value_flags: HashSet<&str> = HashSet::new();
    for fl in &top_spec.flags {
        if fl.takes_value() {
            if let Some(sh) = &fl.short {
                value_flags.insert(sh.as_str());
            }
            if let Some(lg) = &fl.long {
                value_flags.insert(lg.as_str());
            }
        }
    }

    let subcmd_names: HashSet<&str> = top_spec
        .subcommands
        .iter()
        .map(|s| s.name.as_str())
        .collect();

    let mut skip_next = false;
    for tok in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if tok == "--" {
            break;
        }
        if tok.starts_with('-') {
            if !tok.contains('=') && value_flags.contains(tok.as_str()) {
                skip_next = true;
            }
            continue;
        }
        if subcmd_names.contains(tok.as_str()) {
            return Some(tok.clone());
        }
        // First non-flag positional token wasn't a subcommand -> stop looking
        break;
    }
    None
}

fn match_flag_spec<'a>(flags: &'a [FlagSpec], tok: &str) -> Option<&'a FlagSpec> {
    flags.iter().find(|fl| {
        fl.short.as_deref() == Some(tok) || fl.long.as_deref() == Some(tok)
    })
}

impl SuggestEngine {
    pub fn new() -> Self {
        let uid = current_uid();
        let home = std::env::var("HOME").ok();
        let cache_dir = resolve_secure_cache_dir(home.as_deref(), uid);
        let index = CommandIndex::build();
        Self {
            index: RwLock::new(index),
            spec_cache: RwLock::new(HashMap::new()),
            negative_cache: RwLock::new(HashMap::new()),
            cache_dir,
            started_at: Instant::now(),
        }
    }

    pub fn stats(&self) -> (usize, usize, u64) {
        let cmds = self.index.read().map(|i| i.commands.len()).unwrap_or(0);
        let specs = self.spec_cache.read().map(|c| c.len()).unwrap_or(0);
        let up = self.started_at.elapsed().as_secs();
        (cmds, specs, up)
    }

    pub fn reload(&self) {
        let new_idx = CommandIndex::build();
        if let Ok(mut w) = self.index.write() {
            *w = new_idx;
        }
        if let Ok(mut c) = self.spec_cache.write() {
            c.clear();
        }
        if let Ok(mut n) = self.negative_cache.write() {
            n.clear();
        }
    }

    pub fn refresh_index_only(&self) {
        let new_idx = CommandIndex::build();
        if let Ok(mut w) = self.index.write() {
            *w = new_idx;
        }
    }

    pub fn get_spec(&self, cmd: &str, subcmd: Option<&str>) -> Option<Arc<CmdSpec>> {
        let key = cache_key(cmd, subcmd);

        if let Ok(cache) = self.spec_cache.read() {
            if let Some(hit) = cache.get(&key) {
                return Some(Arc::clone(hit));
            }
        }

        if let Ok(neg) = self.negative_cache.read() {
            if let Some(ts) = neg.get(&key) {
                if ts.elapsed() < Duration::from_secs(600) {
                    return None;
                }
            }
        }

        let (bin_path, bin_mtime, is_known, zsh_paths, fish_path, man_pages_has_target) = {
            let idx = self.index.read().ok()?;
            let meta = idx.commands.get(cmd);
            let known = meta.is_some();
            let bp = meta.and_then(|m| m.path.clone());
            let bm = meta.map(|m| m.mtime).unwrap_or(0);
            let zp = idx.zsh_specs.get(cmd).cloned().unwrap_or_default();
            let fp = idx.fish_specs.get(cmd).cloned();
            let target = match subcmd {
                Some(s) => format!("{cmd}-{s}"),
                None => cmd.to_string(),
            };
            let has_man = idx.man_pages.contains(&target) || idx.man_pages.contains(cmd);
            (bp, bm, known, zp, fp, has_man)
        };

        if !is_known && zsh_paths.is_empty() && fish_path.is_none() {
            return None;
        }

        // Try disk cache
        let uid = current_uid();
        let cache_file = self.cache_dir.join(safe_cache_filename(&key));
        if let Some(disk_txt) = read_secure_cache_file(&cache_file, uid) {
            if let Some(parsed) = deserialize_cmd_spec(&disk_txt) {
                if parsed.bin_mtime == bin_mtime {
                    let arc = Arc::new(parsed);
                    if let Ok(mut cache) = self.spec_cache.write() {
                        cache.insert(key, Arc::clone(&arc));
                    }
                    return Some(arc);
                }
            }
        }

        // Build spec from preset sources: zsh -> fish -> --help -> man fallback
        let mut all_subcmds = Vec::new();
        let mut all_flags = Vec::new();

        if !zsh_paths.is_empty() {
            let (sc, fl) = zsh_comp::parse_zsh_completion_files(&zsh_paths, cmd, subcmd);
            all_subcmds.extend(sc);
            all_flags.extend(fl);
        }

        if let Some(fp) = &fish_path {
            let (sc, fl) = fish_comp::parse_fish_completion_file(fp, cmd, subcmd);
            all_subcmds.extend(sc);
            all_flags.extend(fl);
        }

        // Always supplement missing subcommands/flags via bounded safe `--help` when needed
        // or for subcommand-rich / clap / docker / cargo / hyprctl tools
        let (hsc, hfl) = help_text::probe_help(cmd, subcmd, bin_path.as_deref());
        all_subcmds.extend(hsc);
        all_flags.extend(hfl);

        // Apply curated plain-English descriptions & missing primaries (e.g. `find`, `apt`, `ls`)
        all_flags.extend(supplement_flags(cmd, subcmd));

        let mut merged_flags = merge_flags(all_flags);
        let merged_subcmds = merge_subcommands(all_subcmds);

        if merged_flags.len() < 3 && man_pages_has_target {
            let man_pages_ref = {
                let idx = self.index.read().ok();
                idx.map(|i| i.man_pages.clone()).unwrap_or_default()
            };
            let mfl = man_page::probe_man_page(cmd, subcmd, &man_pages_ref);
            if !mfl.is_empty() {
                let mut combined = merged_flags;
                combined.extend(mfl);
                merged_flags = merge_flags(combined);
            }
        }

        if merged_flags.is_empty() && merged_subcmds.is_empty() {
            if let Ok(mut neg) = self.negative_cache.write() {
                neg.insert(key, Instant::now());
            }
            return None;
        }

        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        let spec = Arc::new(CmdSpec {
            cmd: cmd.to_string(),
            subcmd: subcmd.map(|s| s.to_string()),
            subcommands: merged_subcmds,
            flags: merged_flags,
            cached_at: now_secs,
            bin_mtime,
        });

        // Persist atomically to disk cache with 0600 permissions
        write_secure_cache_file(&self.cache_dir, &key, &serialize_cmd_spec(&spec));

        if let Ok(mut cache) = self.spec_cache.write() {
            cache.insert(key, Arc::clone(&spec));
        }
        Some(spec)
    }

    pub fn warm_common_tools(&self) {
        let top_cmds = [
            "git",
            "docker",
            "systemctl",
            "journalctl",
            "curl",
            "rg",
            "fd",
            "eza",
            "ssh",
            "rsync",
            "tar",
            "grep",
            "find",
            "apt",
            "cargo",
            "hyprctl",
            "fastfetch",
            "gh",
            "ls",
            "chmod",
            "chown",
            "rm",
            "cp",
            "mv",
            "ip",
            "ss",
            "python3",
            "npm",
            "ffmpeg",
            "flatpak",
            "sudo",
        ];
        for c in top_cmds {
            let _ = self.get_spec(c, None);
        }

        let sub_pairs = [
            ("git", "commit"),
            ("git", "checkout"),
            ("git", "switch"),
            ("git", "log"),
            ("git", "diff"),
            ("git", "push"),
            ("git", "pull"),
            ("git", "reset"),
            ("git", "branch"),
            ("git", "stash"),
            ("git", "add"),
            ("git", "rebase"),
            ("git", "status"),
            ("docker", "run"),
            ("docker", "ps"),
            ("docker", "compose"),
            ("docker", "build"),
            ("docker", "exec"),
            ("docker", "logs"),
            ("cargo", "build"),
            ("cargo", "test"),
            ("cargo", "run"),
            ("cargo", "check"),
            ("cargo", "clippy"),
        ];
        for (c, s) in sub_pairs {
            let _ = self.get_spec(c, Some(s));
        }
    }

    fn resolve_context(&self, cwd: &str, buffer: &str, include_flags_on_empty: bool) -> (ParsedContext, Vec<QueryItem>) {
        let ctx = lexer::parse(buffer);

        if ctx.is_command_pos {
            if ctx.current_word.is_empty() {
                return (ctx, Vec::new());
            }
            let items = self
                .index
                .read()
                .map(|idx| idx.match_commands(&ctx.current_word, 60))
                .unwrap_or_default();
            return (ctx, items);
        }

        let Some(cmd) = &ctx.cmd else {
            return (ctx, Vec::new());
        };

        let top_spec = self.get_spec(cmd, None);
        let active_sub = top_spec
            .as_ref()
            .and_then(|ts| find_active_subcommand(&ctx.args, ts));
        let sub_spec = active_sub
            .as_deref()
            .and_then(|s| self.get_spec(cmd, Some(s)));

        // Choose primary flag pool (use subcommand flags exclusively when available so global-only parent flags do not leak)
        let active_flags: Vec<FlagSpec> = if let Some(ss) = sub_spec.as_ref().filter(|s| !s.flags.is_empty()) {
            ss.flags.clone()
        } else if let Some(ts) = &top_spec {
            ts.flags.clone()
        } else {
            Vec::new()
        };

        // Check enum value completion right after a flag like `curl -X `
        if !ctx.current_word.starts_with('-') {
            if let Some(prev) = &ctx.prev_token {
                if let Some(fl) = match_flag_spec(&active_flags, prev) {
                    if !fl.values.is_empty() {
                        let mut vals: Vec<QueryItem> = fl
                            .values
                            .iter()
                            .filter(|v| v.starts_with(&ctx.current_word))
                            .map(|v| QueryItem {
                                insert: v.clone(),
                                label: v.clone(),
                                kind: CandidateKind::Value,
                                desc: sanitize_field(&format!("value for {prev}: {}", fl.desc)),
                            })
                            .collect();
                        vals.sort_by(|a, b| a.insert.cmp(&b.insert));
                        if !vals.is_empty() {
                            return (ctx, vals);
                        }
                    }
                }
            }
        }

        let word = &ctx.current_word;

        if word.starts_with("--") {
            let items = collect_flag_items(
                Some(cmd.as_str()),
                active_sub.as_deref(),
                &active_flags,
                &ctx.used_flags,
                word,
                true,
            );
            return (ctx, items);
        }

        if word.starts_with('-') {
            let items = collect_flag_items(
                Some(cmd.as_str()),
                active_sub.as_deref(),
                &active_flags,
                &ctx.used_flags,
                word,
                false,
            );
            return (ctx, items);
        }

        // Non-flag word or trailing space
        let mut items = Vec::new();

        // 1. Subcommands if no subcommand has been chosen yet
        if active_sub.is_none() {
            if let Some(ts) = &top_spec {
                let mut subs: Vec<&SubcmdSpec> = ts
                    .subcommands
                    .iter()
                    .filter(|s| s.name.starts_with(word.as_str()))
                    .collect();
                subs.sort_by(|a, b| {
                    let a_exact = a.name == *word;
                    let b_exact = b.name == *word;
                    let a_cur = curated_subcmd_rank(cmd, &a.name).unwrap_or(usize::MAX);
                    let b_cur = curated_subcmd_rank(cmd, &b.name).unwrap_or(usize::MAX);
                    b_exact
                        .cmp(&a_exact)
                        .then_with(|| a_cur.cmp(&b_cur))
                        .then_with(|| a.name.len().cmp(&b.name.len()))
                        .then_with(|| a.name.cmp(&b.name))
                });
                for s in subs {
                    items.push(QueryItem {
                        insert: s.name.clone(),
                        label: s.name.clone(),
                        kind: CandidateKind::Subcommand,
                        desc: s.desc.clone(),
                    });
                }
            }
        }

        // 2. Preset dynamic targets (SSH hosts, systemd units, Makefile targets, package.json scripts)
        let dyn_items = providers::dynamic_targets(cmd, active_sub.as_deref(), &ctx.args, cwd, word);
        items.extend(dyn_items);

        // 3. In interactive LIST mode (Alt+Down / Ctrl+Space), include all unused flags even before typing `-`
        if include_flags_on_empty {
            let flag_items = collect_flag_items(
                Some(cmd.as_str()),
                active_sub.as_deref(),
                &active_flags,
                &ctx.used_flags,
                "",
                false,
            );
            items.extend(flag_items);
        }

        (ctx, items)
    }

    pub fn query_list(&self, cwd: &str, buffer: &str) -> Vec<QueryItem> {
        let (_, items) = self.resolve_context(cwd, buffer, true);
        items
    }

    pub fn query_suggest(&self, cwd: &str, buffer: &str) -> Option<(String, QueryItem, usize)> {
        let (ctx, items) = self.resolve_context(cwd, buffer, false);
        if items.is_empty() {
            return None;
        }

        // If user is typing a command name that is ALREADY an exact valid command
        // (e.g. "git", "ls", "ssh"), don't noisily suggest longer variants like "gitk" / "lscpu".
        if ctx.is_command_pos {
            let is_exact = self
                .index
                .read()
                .map(|idx| idx.is_known_command(&ctx.current_word))
                .unwrap_or(false);
            if is_exact {
                return None;
            }
        }

        // Never suggest on empty current word passively (except enum values after `-X `)
        if ctx.current_word.is_empty() {
            let first_is_val = items.first().map(|i| i.kind == CandidateKind::Value).unwrap_or(false);
            if !first_is_val {
                return None;
            }
        }

        // Must strictly complete beyond what user already typed (prefix invariant!)
        let chosen = items
            .iter()
            .find(|it| it.insert.starts_with(&ctx.current_word) && it.insert != ctx.current_word)?
            .clone();

        let full_buf = format!("{}{}", ctx.prefix_before_word, chosen.insert);
        if !full_buf.starts_with(buffer) || full_buf == buffer {
            return None;
        }

        Some((full_buf, chosen, items.len()))
    }

    pub fn format_menu_rows(&self, category: &str, pipe_only: bool) -> String {
        let idx = match self.index.read() {
            Ok(i) => i,
            Err(_) => return String::new(),
        };
        if category.eq_ignore_ascii_case("✦ Recipes") || category.eq_ignore_ascii_case("Recipes") {
            let items = if pipe_only { PIPE_RECIPES } else { RECIPES };
            let mut out = String::new();
            for (cmd_tpl, tag, desc) in items {
                if !recipe_available(&idx, cmd_tpl) {
                    continue;
                }
                let color = category_color(tag);
                let tag_badge = format!("[{tag}]");
                out.push_str(&format!(
                    "{cmd_tpl}\t\x1b[1;32m{cmd_tpl:<28}\x1b[0m {color}{tag_badge:<12}\x1b[0m \x1b[2m{desc}\x1b[0m\n"
                ));
            }
            return out;
        }

        let cmds = idx.menu_commands(category, pipe_only);
        let mut out = String::with_capacity(cmds.len() * 64);
        for (name, meta) in cmds {
            let color = category_color(meta.category);
            let cat_tag = format!("[{}]", meta.category);
            let summary = if !meta.summary.is_empty() {
                meta.summary.as_str()
            } else {
                meta.source_desc.as_str()
            };
            // Col 1: raw cmd (for selection & optional preview)
            // Col 2: styled display + searchable text (`--with-nth=2`)
            out.push_str(&format!(
                "{name}\t\x1b[1m{name:<18}\x1b[0m {color}{cat_tag:<12}\x1b[0m \x1b[2m{summary}\x1b[0m\n"
            ));
        }
        out
    }

    pub fn format_tab_header(&self, active_idx: usize, pipe_only: bool) -> String {
        let counts = self
            .index
            .read()
            .map(|i| i.category_counts(pipe_only))
            .unwrap_or_default();
        let active_cat = category_by_index(active_idx);

        let mut bar = String::new();
        for (i, (cat, _cnt)) in counts.iter().enumerate() {
            if i > 0 {
                bar.push(' ');
            }
            if *cat == active_cat {
                bar.push_str(&format!("\x1b[1;7m {cat} \x1b[0m"));
            } else {
                bar.push_str(&format!("\x1b[2m {cat} \x1b[0m"));
            }
        }
        if pipe_only {
            format!(
                "{bar}\n\x1b[2mPipe-compatible commands only · Tab/Shift+Tab: category · Alt+1..0: jump · Enter: add to pipe\x1b[0m"
            )
        } else {
            format!(
                "{bar}\n\x1b[2mTab/Shift+Tab: category · Alt+1..0: jump · Enter: pick & add flags/pipes · Alt+Enter: insert command\x1b[0m"
            )
        }
    }

    pub fn category_label(&self, active_idx: usize, pipe_only: bool) -> String {
        let active_cat = category_by_index(active_idx);
        let count = self
            .index
            .read()
            .map(|i| {
                i.category_counts(pipe_only)
                    .into_iter()
                    .find(|(c, _)| *c == active_cat)
                    .map(|(_, n)| n)
                    .unwrap_or(0)
            })
            .unwrap_or(0);
        if pipe_only {
            format!(" Pipe Into — {active_cat} ({count}) ")
        } else if active_cat == "★ Essentials" {
            format!(" ★ Essentials ({count} everyday commands) ")
        } else {
            format!(" {active_cat} ({count}) ")
        }
    }

    pub fn explain_command(&self, buffer: &str) -> String {
        let trimmed = buffer.trim();
        if trimmed.is_empty() {
            return String::new();
        }

        // Split buffer at top-level |, &&, ||, >>, > outside quotes
        let bytes = trimmed.as_bytes();
        let n = bytes.len();
        let mut parts: Vec<(&'static str, String)> = Vec::new();
        let mut cur_op: &'static str = "";
        let mut seg_start = 0usize;
        let mut i = 0usize;
        let mut in_sq = false;
        let mut in_dq = false;
        let mut esc = false;

        while i < n {
            let b = bytes[i];
            if esc {
                esc = false;
                i += 1;
                continue;
            }
            if in_sq {
                if b == b'\'' {
                    in_sq = false;
                }
                i += 1;
                continue;
            }
            if in_dq {
                if b == b'\\' {
                    esc = true;
                } else if b == b'"' {
                    in_dq = false;
                }
                i += 1;
                continue;
            }
            if b == b'\\' {
                esc = true;
                i += 1;
                continue;
            }
            if b == b'\'' {
                in_sq = true;
                i += 1;
                continue;
            }
            if b == b'"' {
                in_dq = true;
                i += 1;
                continue;
            }
            if b == b'|' {
                let (op, step) = if i + 1 < n && bytes[i + 1] == b'|' {
                    ("||", 2)
                } else {
                    ("|", 1)
                };
                parts.push((cur_op, trimmed[seg_start..i].trim().to_string()));
                cur_op = op;
                i += step;
                seg_start = i;
                continue;
            }
            if b == b'&' && i + 1 < n && bytes[i + 1] == b'&' {
                parts.push((cur_op, trimmed[seg_start..i].trim().to_string()));
                cur_op = "&&";
                i += 2;
                seg_start = i;
                continue;
            }
            if b == b'>' {
                let (op, step) = if i + 1 < n && bytes[i + 1] == b'>' {
                    (">>", 2)
                } else {
                    (">", 1)
                };
                parts.push((cur_op, trimmed[seg_start..i].trim().to_string()));
                cur_op = op;
                i += step;
                seg_start = i;
                continue;
            }
            i += 1;
        }
        parts.push((cur_op, trimmed[seg_start..].trim().to_string()));

        let multi = parts.len() > 1;
        let mut out = String::new();
        for (idx, (op, seg)) in parts.into_iter().enumerate() {
            if seg.is_empty() {
                continue;
            }
            if idx > 0 {
                let connector = match op {
                    "|" => "  → pipe into →  ",
                    "&&" => "  → then if OK →  ",
                    "||" => "  → else if fails →  ",
                    ">" => "  → save output to ",
                    ">>" => "  → append output to ",
                    _ => "  →  ",
                };
                out.push_str(connector);
                if matches!(op, ">" | ">>") {
                    out.push_str(&seg);
                    continue;
                }
            }

            let padded = format!("{seg} ");
            let ctx = lexer::parse(&padded);
            let Some(cmd) = ctx.cmd.as_deref() else {
                if ctx.is_command_pos && (seg == "sudo" || seg.starts_with("sudo ")) {
                    out.push_str(curated_description("sudo").unwrap_or("Run a command as administrator"));
                } else {
                    out.push_str(&seg);
                }
                continue;
            };
            let top_spec = self.get_spec(cmd, None);
            let active_sub = top_spec
                .as_ref()
                .and_then(|ts| find_active_subcommand(&ctx.args, ts));

            let desc = if let Some(sub) = &active_sub {
                let sub_desc = top_spec
                    .as_ref()
                    .and_then(|ts| ts.subcommands.iter().find(|s| &s.name == sub))
                    .map(|s| s.desc.as_str())
                    .unwrap_or("");
                if sub_desc.is_empty() || multi {
                    format!("{cmd} {sub}")
                } else {
                    format!("{cmd} {sub} — {sub_desc}")
                }
            } else {
                let cmd_desc = self
                    .index
                    .read()
                    .ok()
                    .and_then(|i| i.commands.get(cmd).map(|m| m.summary.clone()))
                    .filter(|s| !s.is_empty())
                    .or_else(|| curated_description(cmd).map(|s| s.to_string()))
                    .unwrap_or_default();
                if cmd_desc.is_empty() {
                    cmd.to_string()
                } else if multi {
                    let short = cmd_desc.split(" (").next().unwrap_or(&cmd_desc);
                    format!("{cmd} ({short})")
                } else {
                    cmd_desc
                }
            };
            out.push_str(&desc);
        }

        sanitize_field(&out)
    }

    pub fn format_styled_list(&self, cwd: &str, buffer: &str, filter_kind: &str) -> String {
        let items = self.query_list(cwd, buffer);
        let mut out = String::new();
        for it in items {
            let matches_kind = match filter_kind {
                "target" => matches!(
                    it.kind,
                    CandidateKind::Host | CandidateKind::Unit | CandidateKind::Target
                ),
                "subcmd" => it.kind == CandidateKind::Subcommand,
                "value" => it.kind == CandidateKind::Value,
                "flag" => it.kind == CandidateKind::Flag,
                _ => true,
            };
            if !matches_kind {
                continue;
            }
            let display = match it.kind {
                CandidateKind::Flag => {
                    let takes_val = it.label.contains('<') || it.label.contains(" [") || it.desc.contains(" | ");
                    let badge = if takes_val {
                        "\x1b[33m[+value]\x1b[0m "
                    } else {
                        ""
                    };
                    format!(
                        "\x1b[1;36m{:<28}\x1b[0m {badge}\x1b[2m{}\x1b[0m",
                        it.label, it.desc
                    )
                }
                CandidateKind::Subcommand => {
                    format!("\x1b[1;35m{:<20}\x1b[0m \x1b[2m{}\x1b[0m", it.label, it.desc)
                }
                CandidateKind::Host | CandidateKind::Unit | CandidateKind::Target | CandidateKind::Value => {
                    format!("\x1b[1;32m{:<24}\x1b[0m \x1b[2m{}\x1b[0m", it.label, it.desc)
                }
                CandidateKind::Command => {
                    format!("\x1b[1m{:<20}\x1b[0m \x1b[2m{}\x1b[0m", it.label, it.desc)
                }
            };
            out.push_str(&format!("{}\t{}\n", sanitize_field(&it.insert), display));
        }
        out
    }

    pub fn safety_check(&self, buffer: &str) -> String {
        safety_warning(buffer).unwrap_or("").to_string()
    }

    pub fn raw_menu_tsv(&self, pipe_only: bool) -> String {
        let mut out = String::with_capacity(4096);
        let idx = match self.index.read() {
            Ok(i) => i,
            Err(_) => return out,
        };
        let recipes = if pipe_only { PIPE_RECIPES } else { RECIPES };
        for (cmd_tpl, tag, desc) in recipes {
            if !recipe_available(&idx, cmd_tpl) {
                continue;
            }
            out.push_str(&format!(
                "recipe\t{}\t{}\t{}\t1\n",
                sanitize_field(cmd_tpl),
                sanitize_field(tag),
                sanitize_field(desc),
            ));
        }
        for (name, meta) in idx.menu_commands("All", pipe_only) {
            let desc = if !meta.summary.is_empty() {
                meta.summary.as_str()
            } else {
                curated_description(name).unwrap_or(meta.source_desc.as_str())
            };
            let ess = if essential_rank(name, pipe_only).is_some() {
                "1"
            } else {
                "0"
            };
            out.push_str(&format!(
                "cmd\t{}\t{}\t{}\t{}\n",
                sanitize_field(name),
                sanitize_field(meta.category),
                sanitize_field(desc),
                ess
            ));
        }
        out
    }

    fn builder_snapshot(&self, cwd: &str, trimmed: &str) -> BuilderSnapshot {
        let padded = format!("{trimmed} ");
        let ctx = lexer::parse(&padded);
        let is_wrapper = ctx.is_command_pos
            && (trimmed == "sudo" || trimmed.ends_with(" sudo") || trimmed.starts_with("sudo "));
        let cmd_str = ctx.cmd.clone();
        let has_args = !ctx.args.is_empty();
        let top_spec = cmd_str.as_deref().and_then(|c| self.get_spec(c, None));
        let active_sub = top_spec
            .as_ref()
            .and_then(|ts| find_active_subcommand(&ctx.args, ts));
        let sub_spec = cmd_str
            .as_deref()
            .zip(active_sub.as_deref())
            .and_then(|(c, s)| self.get_spec(c, Some(s)));

        let active_flags: Vec<FlagSpec> =
            if let Some(ss) = sub_spec.as_ref().filter(|s| !s.flags.is_empty()) {
                ss.flags.clone()
            } else if let Some(ts) = &top_spec {
                ts.flags.clone()
            } else {
                Vec::new()
            };

        let prev_flag = ctx
            .prev_token
            .as_deref()
            .and_then(|pt| match_flag_spec(&active_flags, pt));
        let pending_enum_vals = prev_flag.map(|fl| !fl.values.is_empty()).unwrap_or(false);
        let pending_flag_arg = prev_flag
            .map(|fl| fl.takes_value() && fl.values.is_empty())
            .unwrap_or(false);

        let unused_flag_count = collect_flag_items(
            cmd_str.as_deref(),
            active_sub.as_deref(),
            &active_flags,
            &ctx.used_flags,
            "",
            false,
        )
        .len();
        let subcmd_count = if active_sub.is_none() {
            top_spec.as_ref().map(|ts| ts.subcommands.len()).unwrap_or(0)
        } else {
            0
        };
        let targets = if !pending_enum_vals && !pending_flag_arg {
            cmd_str
                .as_deref()
                .map(|c| providers::dynamic_targets(c, active_sub.as_deref(), &ctx.args, cwd, ""))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let can_pipe_or_redir = cmd_str.as_deref().map(produces_pipe_stdout).unwrap_or(false)
            && !pending_enum_vals
            && !pending_flag_arg;
        let has_redir = ctx
            .args
            .iter()
            .any(|a| a == ">" || a == ">>" || a.starts_with('>'));

        let pending_flag = ctx.prev_token.clone().unwrap_or_default();
        let (pending_kind, pending_hint, pending_desc) = if pending_enum_vals {
            let fl = prev_flag.unwrap();
            ("value", fl.values.join("|"), fl.desc.clone())
        } else if pending_flag_arg {
            let fl = prev_flag.unwrap();
            (
                "arg_for_flag",
                fl.arg_hint.clone().unwrap_or_else(|| "<value>".to_string()),
                fl.desc.clone(),
            )
        } else {
            ("", String::new(), String::new())
        };

        BuilderSnapshot {
            is_wrapper,
            cmd_str,
            has_args,
            active_flags,
            unused_flag_count,
            subcmd_count,
            targets,
            can_pipe_or_redir,
            has_redir,
            pending_kind,
            pending_flag,
            pending_hint,
            pending_desc,
        }
    }

    pub fn raw_items_tsv(&self, cwd: &str, buf: &str, want_kind: &str) -> String {
        let trimmed = buf.trim();
        let query = if trimmed.is_empty() {
            String::new()
        } else {
            format!("{trimmed} ")
        };
        let snap = self.builder_snapshot(cwd, trimmed);
        let items = self.query_list(cwd, &query);
        let mut out = String::new();
        for it in items {
            let ok = match want_kind {
                "target" => matches!(
                    it.kind,
                    CandidateKind::Host | CandidateKind::Unit | CandidateKind::Target
                ),
                "subcmd" => it.kind == CandidateKind::Subcommand,
                "value" => it.kind == CandidateKind::Value,
                "flag" => it.kind == CandidateKind::Flag,
                _ => true,
            };
            if !ok {
                continue;
            }
            let (takes_val, vals_csv) = if it.kind == CandidateKind::Flag {
                let fl_opt = match_flag_spec(&snap.active_flags, &it.insert);
                let tv = fl_opt.map(|f| f.takes_value()).unwrap_or_else(|| {
                    it.label.contains('<') || it.label.contains(" [") || it.desc.contains(" | ")
                });
                let vc = fl_opt.map(|f| f.values.join("|")).unwrap_or_default();
                (if tv { "1" } else { "0" }, vc)
            } else {
                ("0", String::new())
            };
            out.push_str(&format!(
                "{}\t{}\t{}\t{}\t{}\n",
                sanitize_field(&it.insert),
                sanitize_field(&it.label),
                sanitize_field(&it.desc),
                takes_val,
                sanitize_field(&vals_csv),
            ));
        }
        out
    }

    pub fn raw_state_tsv(&self, cwd: &str, buf: &str) -> String {
        let trimmed = buf.trim();
        let snap = self.builder_snapshot(cwd, trimmed);
        let target_label = if let Some(first) = snap.targets.first() {
            match first.kind {
                CandidateKind::Host => "saved servers",
                CandidateKind::Unit => "services",
                CandidateKind::Target => "project targets",
                _ => "targets",
            }
        } else {
            "targets"
        };
        let explain = self.explain_command(trimmed);
        let safety = self.safety_check(trimmed);
        format!(
            "META\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\nEXPLAIN\t{}\nSAFETY\t{}\n",
            if snap.is_wrapper { "1" } else { "0" },
            if snap.has_args { "1" } else { "0" },
            snap.subcmd_count,
            snap.targets.len(),
            target_label,
            snap.unused_flag_count,
            if snap.can_pipe_or_redir { "1" } else { "0" },
            if snap.has_redir { "1" } else { "0" },
            snap.pending_kind,
            sanitize_field(&snap.pending_flag),
            sanitize_field(&snap.pending_hint),
            sanitize_field(&snap.pending_desc),
            sanitize_field(&explain),
            sanitize_field(&safety),
        )
    }

    pub fn format_builder_actions(&self, cwd: &str, buffer: &str, prev_cmd: Option<&str>) -> String {
        let trimmed = buffer.trim();
        let mut out = String::new();
        if trimmed.is_empty() {
            return out;
        }
        let can_undo = prev_cmd.map(|s| !s.trim().is_empty()).unwrap_or(false);

        let snap = self.builder_snapshot(cwd, trimmed);

        let mut push_row = |id: &str, color: &str, title: &str, hint: &str| {
            out.push_str(&format!(
                "{id}\t{color}{title:<46}\x1b[0m \x1b[2m{hint}\x1b[0m\n"
            ));
        };

        // Special handling when cursor sits after wrapper `sudo` waiting for the target command
        if snap.is_wrapper {
            push_row(
                "wrap_cmd",
                "\x1b[1;35m",
                "▸  Choose command to run as admin (root)",
                "Pick which command you want to run with sudo",
            );
            let sudo_spec = self.get_spec("sudo", None);
            let sudo_flag_cnt = sudo_spec
                .as_ref()
                .map(|sp| {
                    let padded = format!("{trimmed} ");
                    let c = lexer::parse(&padded);
                    collect_flag_items(Some("sudo"), None, &sp.flags, &c.used_flags, "", false).len()
                })
                .unwrap_or(0);
            if sudo_flag_cnt > 0 {
                push_row(
                    "flags",
                    "\x1b[1;34m",
                    &format!("⚑  Add sudo options ({sudo_flag_cnt} available)"),
                    "Change user (-u), preserve env (-E), login shell (-i)",
                );
            }
            push_row(
                "done",
                "\x1b[1;32m",
                "✓  Done — Put on terminal prompt",
                "Paste built command onto your terminal ready to run or tweak",
            );
            if let Some(prev) = prev_cmd.filter(|s| !s.trim().is_empty()) {
                push_row(
                    "undo",
                    "\x1b[2m",
                    "↶  Undo last step",
                    &format!("Go back to: {}", sanitize_field(prev)),
                );
            } else {
                push_row(
                    "restart",
                    "\x1b[2m",
                    "←  Pick a different command",
                    "Return to Step 1 command selector",
                );
            }
            return out;
        }

        let cmd_str = snap.cmd_str.as_deref();
        let pending_enum_vals = snap.pending_kind == "value";
        let pending_flag_arg = snap.pending_kind == "arg_for_flag";
        let unused_flag_count = snap.unused_flag_count;
        let subcmd_count = snap.subcmd_count;
        let targets = snap.targets;
        let can_pipe_or_redir = snap.can_pipe_or_redir;
        let has_redir = snap.has_redir;

        let push_done = |push: &mut dyn FnMut(&str, &str, &str, &str)| {
            push(
                "done",
                "\x1b[1;32m",
                "✓  Done — Put on terminal prompt",
                "Paste built command onto your terminal ready to run or tweak",
            );
        };

        if pending_enum_vals {
            let pt = &snap.pending_flag;
            let choices: Vec<&str> = snap.pending_hint.split('|').filter(|s| !s.is_empty()).collect();
            let title = format!("◎  Choose value for {pt} ({} presets)", choices.len());
            let hint = format!("Choices: {}", choices.join(" | "));
            push_row("value", "\x1b[1;33m", &title, &hint);
            push_done(&mut push_row);
        } else if pending_flag_arg {
            let pt = &snap.pending_flag;
            let h = if snap.pending_hint.is_empty() {
                "<value>"
            } else {
                snap.pending_hint.as_str()
            };
            let title = format!("✎  Enter value for {pt} {h}");
            push_row("arg_for_flag", "\x1b[1;33m", &title, &snap.pending_desc);
            push_done(&mut push_row);
        } else {
            // Once command has been extended (can_undo), put "Done" on row #1 — UNLESS the active
            // command (e.g. wrapped via `sudo systemctl` or chained via `&& git`) still expects a
            // primary subcommand and none has been chosen yet.
            let defer_done = !can_undo || (subcmd_count > 0 && !snap.has_args);
            if !defer_done {
                push_done(&mut push_row);
            }

            if subcmd_count > 0 {
                let title = format!("▸  Choose an action / subcommand ({subcmd_count})");
                let c = cmd_str.unwrap_or("command");
                push_row("subcmd", "\x1b[1;35m", &title, &format!("Pick what you want {c} to do"));
            }

            if !targets.is_empty() {
                let kind_label = match targets[0].kind {
                    CandidateKind::Host => "saved servers",
                    CandidateKind::Unit => "services",
                    CandidateKind::Target => "project targets",
                    _ => "preset targets",
                };
                let title = format!("◎  Pick preset target ({} {kind_label})", targets.len());
                push_row("target", "\x1b[1;36m", &title, "From your SSH config, systemd, or project");
            }

            if unused_flag_count > 0 {
                let title = format!("⚑  Add options / flags ({unused_flag_count} available)");
                push_row(
                    "flags",
                    "\x1b[1;34m",
                    &title,
                    "Browse & multi-select flags in plain English",
                );
            }

            push_row(
                "arg",
                "\x1b[1;37m",
                "✎  Add file, folder, URL, or text",
                "Pick from current folder or type any value",
            );

            if defer_done {
                push_done(&mut push_row);
            }

            if can_pipe_or_redir {
                push_row(
                    "pipe",
                    "\x1b[1;36m",
                    "│  Send output to another command  ( | )",
                    "Filter, search, sort, count, or copy output into clipboard",
                );
            }

            push_row(
                "and",
                "\x1b[1;32m",
                "&  Then run another command        ( && )",
                "Pick another command to run next if this one succeeds",
            );
            push_row(
                "or",
                "\x1b[1;33m",
                "‖  Fallback command if this fails  ( || )",
                "Backup command that runs only if this one fails",
            );

            if can_pipe_or_redir && !has_redir {
                push_row(
                    "redir_out",
                    "\x1b[35m",
                    "›  Save output to a file           ( > )",
                    "Write output into a file (replaces existing contents)",
                );
                push_row(
                    "redir_append",
                    "\x1b[35m",
                    "»  Append output to a file         ( >> )",
                    "Add output onto the end of a file",
                );
            }
        }

        if let Some(prev) = prev_cmd.filter(|s| !s.trim().is_empty()) {
            push_row(
                "undo",
                "\x1b[2m",
                "↶  Undo last step",
                &format!("Go back to: {}", sanitize_field(prev)),
            );
        } else {
            push_row(
                "restart",
                "\x1b[2m",
                "←  Pick a different command",
                "Return to Step 1 command selector",
            );
        }

        out
    }

    pub fn format_preview(&self, cwd: &str, cmd: &str, subcmd: Option<&str>) -> String {
        let clean_cmd = cmd.trim();
        let clean_sub = subcmd
            .map(|s| s.trim())
            .filter(|s| !s.is_empty() && *s != "__NONE__" && *s != "__INSERT_ONLY__");

        if clean_cmd.is_empty() || clean_cmd == "__NONE__" || clean_cmd == "__INSERT_ONLY__" {
            return "\x1b[2mSelect a command to preview its preset subcommands and flags.\x1b[0m\n"
                .to_string();
        }

        let (cat, summary) = self
            .index
            .read()
            .ok()
            .and_then(|idx| {
                idx.commands.get(clean_cmd).map(|m| {
                    let s = if !m.summary.is_empty() {
                        m.summary.clone()
                    } else {
                        curated_description(clean_cmd)
                            .unwrap_or(m.source_desc.as_str())
                            .to_string()
                    };
                    (m.category, s)
                })
            })
            .unwrap_or(("Other", curated_description(clean_cmd).unwrap_or("").to_string()));

        let spec = self.get_spec(clean_cmd, clean_sub);
        let color = category_color(cat);

        let mut out = String::new();
        match clean_sub {
            Some(sub) => out.push_str(&format!(
                "\x1b[1;36m{clean_cmd} {sub}\x1b[0m  {color}[{cat}]\x1b[0m\n"
            )),
            None => out.push_str(&format!(
                "\x1b[1;36m{clean_cmd}\x1b[0m  {color}[{cat}]\x1b[0m\n"
            )),
        }
        if !summary.is_empty() {
            out.push_str(&format!("\x1b[2m{summary}\x1b[0m\n"));
        }

        let empty_used = HashSet::new();
        let targets = providers::dynamic_targets(clean_cmd, clean_sub, &[], cwd, "");
        if !targets.is_empty() {
            out.push_str(&format!(
                "\n\x1b[1;33mPreset Targets ({})\x1b[0m\n",
                targets.len()
            ));
            for t in targets.iter().take(20) {
                out.push_str(&format!(
                    "  \x1b[32m{:<24}\x1b[0m {}\n",
                    t.label, t.desc
                ));
            }
        }

        if let Some(sp) = &spec {
            if clean_sub.is_none() && !sp.subcommands.is_empty() {
                let mut subs: Vec<&SubcmdSpec> = sp.subcommands.iter().collect();
                subs.sort_by(|a, b| a.name.cmp(&b.name));
                out.push_str(&format!(
                    "\n\x1b[1;35mSubcommands ({})\x1b[0m\n",
                    subs.len()
                ));
                for s in subs.iter().take(35) {
                    out.push_str(&format!("  \x1b[35m{:<18}\x1b[0m {}\n", s.name, s.desc));
                }
                if subs.len() > 35 {
                    out.push_str(&format!("  \x1b[2m... and {} more\x1b[0m\n", subs.len() - 35));
                }
            }

            let flag_items = collect_flag_items(
                Some(clean_cmd),
                clean_sub,
                &sp.flags,
                &empty_used,
                "",
                false,
            );
            if !flag_items.is_empty() {
                out.push_str(&format!(
                    "\n\x1b[1;34mFlags ({})\x1b[0m\n",
                    flag_items.len()
                ));
                for fl in flag_items.iter().take(80) {
                    out.push_str(&format!(
                        "  \x1b[1m{:<28}\x1b[0m \x1b[2m{}\x1b[0m\n",
                        fl.label, fl.desc
                    ));
                }
                if flag_items.len() > 80 {
                    out.push_str(&format!(
                        "  \x1b[2m... and {} more (use Ctrl+Space flag picker)\x1b[0m\n",
                        flag_items.len() - 80
                    ));
                }
            } else if targets.is_empty() && (clean_sub.is_some() || sp.subcommands.is_empty()) {
                out.push_str(
                    "\n\x1b[2mNo documented flags found (Enter / Alt+Enter to insert command)\x1b[0m\n",
                );
            }
        } else if targets.is_empty() {
            out.push_str(
                "\n\x1b[2mNo documented flags found (Enter / Alt+Enter to insert command)\x1b[0m\n",
            );
        }

        out.push_str(
            "\n\x1b[2mEnter: pick flags/subcmds · Alt+Enter: insert · Shift+↑/↓: scroll\x1b[0m\n",
        );
        out
    }
}

fn collect_flag_items(
    cmd: Option<&str>,
    subcmd: Option<&str>,
    flags: &[FlagSpec],
    used_flags: &HashSet<String>,
    prefix: &str,
    long_only_match: bool,
) -> Vec<QueryItem> {
    let mut matched: Vec<(&FlagSpec, String)> = Vec::new();
    let mut seen_inserts = HashSet::new();

    for fl in flags {
        if fl.matches_used(used_flags) {
            continue;
        }
        let insert = if long_only_match {
            match &fl.long {
                Some(lg) if lg.starts_with(prefix) => lg.clone(),
                _ => continue,
            }
        } else if prefix == "-" {
            // Single `-`: prefer short option if available, else long option
            match (&fl.short, &fl.long) {
                (Some(sh), _) => sh.clone(),
                (None, Some(lg)) => lg.clone(),
                (None, None) => continue,
            }
        } else if prefix.is_empty() {
            // Trailing space cycle / picker: prefer clear `--long` form if available, else `-s`
            match fl.primary_insert() {
                Some(p) => p.to_string(),
                None => continue,
            }
        } else if let Some(sh) = &fl.short {
            if sh.starts_with(prefix) {
                sh.clone()
            } else if let Some(lg) = &fl.long {
                if lg.starts_with(prefix) {
                    lg.clone()
                } else {
                    continue;
                }
            } else {
                continue;
            }
        } else if let Some(lg) = &fl.long {
            if lg.starts_with(prefix) {
                lg.clone()
            } else {
                continue;
            }
        } else {
            continue;
        };

        if seen_inserts.insert(insert.clone()) {
            matched.push((fl, insert));
        }
    }

    matched.sort_by(|(a_fl, a_ins), (b_fl, b_ins)| {
        let a_meta = is_meta_flag(a_fl);
        let b_meta = is_meta_flag(b_fl);
        let a_rank = cmd
            .and_then(|c| curated_flag_rank(c, subcmd, a_fl.short.as_deref(), a_fl.long.as_deref()))
            .unwrap_or(usize::MAX);
        let b_rank = cmd
            .and_then(|c| curated_flag_rank(c, subcmd, b_fl.short.as_deref(), b_fl.long.as_deref()))
            .unwrap_or(usize::MAX);
        let a_has_desc = !a_fl.desc.is_empty();
        let b_has_desc = !b_fl.desc.is_empty();
        let a_has_both = a_fl.short.is_some() && a_fl.long.is_some();
        let b_has_both = b_fl.short.is_some() && b_fl.long.is_some();
        a_meta
            .cmp(&b_meta)
            .then_with(|| a_rank.cmp(&b_rank))
            .then_with(|| b_has_desc.cmp(&a_has_desc))
            .then_with(|| b_has_both.cmp(&a_has_both))
            .then_with(|| a_ins.len().cmp(&b_ins.len()))
            .then_with(|| a_ins.cmp(b_ins))
    });

    matched
        .into_iter()
        .map(|(fl, insert)| {
            let label = fl.display_label();
            let desc = if fl.values.is_empty() {
                fl.desc.clone()
            } else {
                sanitize_field(&format!("{} [{}]", fl.desc, fl.values.join("|")))
            };
            QueryItem {
                insert,
                label,
                kind: CandidateKind::Flag,
                desc,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_prefix_invariant_and_no_typo_autofill() {
        let engine = SuggestEngine::new();
        assert!(engine.query_suggest("/tmp", "dsafsd").is_none());
        assert!(engine.query_suggest("/tmp", "ssh unknown-host@").is_none());

        if let Some((full, item, _)) = engine.query_suggest("/tmp", "git com") {
            assert!(full.starts_with("git com"));
            assert_eq!(full, "git commit");
            assert_eq!(item.kind, CandidateKind::Subcommand);
        }
    }

    #[test]
    fn test_flag_dedup_and_passive_vs_list() {
        let engine = SuggestEngine::new();
        // Passive SUGGEST should NOT pop random flags on trailing space
        assert!(engine.query_suggest("/tmp", "curl ").is_none());
        // Interactive LIST on trailing space SHOULD list curl flags
        let list = engine.query_list("/tmp", "curl ");
        assert!(!list.is_empty());

        // Used flag exclusion
        let list2 = engine.query_list("/tmp", "git commit --amend --");
        assert!(!list2.iter().any(|it| it.insert == "--amend"));

        // Subcommand flag isolation: git commit should NOT inherit global-only `--bare`
        let list_commit = engine.query_list("/tmp", "git commit ");
        assert!(!list_commit.iter().any(|it| it.insert == "--bare"));
    }

    #[test]
    fn test_menu_no_flags_and_pipe_filter_and_builder_actions() {
        let engine = SuggestEngine::new();
        let ess_rows = engine.format_menu_rows("★ Essentials", false);
        assert!(!ess_rows.is_empty());
        let first_cmd = ess_rows.lines().next().and_then(|l| l.split('\t').next()).unwrap_or("");
        assert_eq!(first_cmd, "ls", "Essentials should lead with ls");

        let all_rows = engine.format_menu_rows("All", false);
        assert!(!all_rows.is_empty());
        for line in all_rows.lines() {
            let cmd = line.split('\t').next().unwrap_or("");
            assert!(
                !cmd.starts_with('-'),
                "command menu row should never be a flag: {cmd}"
            );
        }

        let pipe_rows = engine.format_menu_rows("★ Essentials", true);
        let pipe_cmds: Vec<&str> = pipe_rows
            .lines()
            .filter_map(|l| l.split('\t').next())
            .collect();
        assert!(pipe_cmds.contains(&"rg"));
        assert!(pipe_cmds.contains(&"sort"));
        assert!(pipe_cmds.contains(&"wc"));
        assert!(!pipe_cmds.contains(&"cd"));
        assert!(!pipe_cmds.contains(&"ls"));

        let net_rows = engine.format_menu_rows("Network", false);
        assert!(net_rows.lines().any(|l| l.starts_with("curl\t")));

        // Verify no fake zsh subcommands on `rg`
        let rg_list = engine.query_list("/tmp", "rg ");
        assert!(
            !rg_list.iter().any(|it| it.kind == CandidateKind::Subcommand),
            "rg should not have fake Zsh subcommands"
        );

        // Plain-English explain checks
        let ex1 = engine.explain_command("rg --ignore-case | wl-copy");
        assert!(ex1.contains("pipe into") && ex1.contains("wl-copy"));
        let ex2 = engine.explain_command("git commit --amend");
        assert!(ex2.contains("git commit"));

        // Smart Row #1 ordering in Builder Hub
        let act_git = engine.format_builder_actions("/tmp", "git", None);
        assert_eq!(act_git.lines().next().and_then(|l| l.split('\t').next()), Some("subcmd"));
        assert!(act_git.contains("done\t"));
        assert!(act_git.contains("pipe\t"));
        assert!(!act_git.contains("undo\t"));

        let act_rg = engine.format_builder_actions("/tmp", "rg", None);
        assert_eq!(act_rg.lines().next().and_then(|l| l.split('\t').next()), Some("flags"));
        assert!(!act_rg.contains("subcmd\t"));

        let act_commit = engine.format_builder_actions("/tmp", "git commit", Some("git"));
        assert_eq!(act_commit.lines().next().and_then(|l| l.split('\t').next()), Some("done"));
        assert!(act_commit.contains("Go back to: git"));

        let act_curl_req = engine.format_builder_actions("/tmp", "curl --request", None);
        assert_eq!(act_curl_req.lines().next().and_then(|l| l.split('\t').next()), Some("value"));
        assert!(!act_curl_req.contains("pipe\t"));

        let act_cd = engine.format_builder_actions("/tmp", "cd", None);
        assert!(!act_cd.contains("pipe\t"));
        assert!(!act_cd.contains("redir_out\t"));
        assert!(act_cd.contains("and\t"));
    }

    #[test]
    fn test_iteration1_curated_ranking_sudo_and_subcommands() {
        let engine = SuggestEngine::new();

        // 1. Everyday flags lead cleanly on core tools (including `-h/--human-readable`)
        let ls_flags = engine.query_list("/tmp", "ls ");
        assert_eq!(ls_flags.first().map(|i| i.insert.as_str()), Some("-l"));
        assert!(ls_flags[..3].iter().any(|i| i.insert == "--human-readable"));

        let rec_rows = engine.format_menu_rows("✦ Recipes", false);
        assert!(rec_rows.contains("ls -lah\t"));
        let pipe_rec_rows = engine.format_menu_rows("✦ Recipes", true);
        assert!(pipe_rec_rows.contains("wl-copy\t"));
        assert!(engine.safety_check("rm -rf /tmp").contains("CAUTION"));
        assert!(engine.safety_check("ls -la").is_empty());

        let find_flags = engine.query_list("/tmp", "find ");
        assert_eq!(find_flags.first().map(|i| i.insert.as_str()), Some("-name"));

        let rg_flags = engine.query_list("/tmp", "rg ");
        assert_eq!(rg_flags.first().map(|i| i.insert.as_str()), Some("--ignore-case"));

        let apt_list = engine.query_list("/tmp", "apt ");
        assert!(apt_list.iter().any(|i| i.kind == CandidateKind::Flag && i.insert == "--yes"));

        // 2. Subcommand recovery + usefulness ranking for systemctl & docker
        let sys_subs: Vec<_> = engine
            .query_list("/tmp", "systemctl ")
            .into_iter()
            .filter(|i| i.kind == CandidateKind::Subcommand)
            .collect();
        assert_eq!(sys_subs.first().map(|i| i.insert.as_str()), Some("status"));

        let docker_subs: Vec<_> = engine
            .query_list("/tmp", "docker ")
            .into_iter()
            .filter(|i| i.kind == CandidateKind::Subcommand)
            .collect();
        assert_eq!(docker_subs.first().map(|i| i.insert.as_str()), Some("ps"));

        // 3. Contextual builder: sudo offers wrap_cmd, sudo systemctl status detects subcmd
        let act_sudo = engine.format_builder_actions("/tmp", "sudo", None);
        assert_eq!(
            act_sudo.lines().next().and_then(|l| l.split('\t').next()),
            Some("wrap_cmd")
        );
        let act_sudo_wrap_sys =
            engine.format_builder_actions("/tmp", "sudo systemctl", Some("sudo"));
        assert_eq!(
            act_sudo_wrap_sys
                .lines()
                .next()
                .and_then(|l| l.split('\t').next()),
            Some("subcmd")
        );
        assert!(act_sudo_wrap_sys.contains("done\t"));
        assert!(act_sudo_wrap_sys.contains("Go back to: sudo"));

        let act_sudo_sys =
            engine.format_builder_actions("/tmp", "sudo systemctl status", Some("sudo systemctl"));
        assert_eq!(
            act_sudo_sys.lines().next().and_then(|l| l.split('\t').next()),
            Some("done")
        );
        assert!(!act_sudo_sys.contains("subcmd\t"));

        let act_sudo_ls = engine.format_builder_actions("/tmp", "sudo ls", Some("sudo"));
        assert_eq!(
            act_sudo_ls.lines().next().and_then(|l| l.split('\t').next()),
            Some("done")
        );

        // 4. SSH host deduplication after host already provided
        let targets_ssh = providers::dynamic_targets(
            "ssh",
            None,
            &["example-host".to_string()],
            "/tmp",
            "",
        );
        assert!(targets_ssh.is_empty());
    }

    #[test]
    fn test_raw_protocol_tsv_for_tui() {
        let engine = SuggestEngine::new();

        let menu = engine.raw_menu_tsv(false);
        assert!(!menu.contains('\x1b'));
        assert!(menu.lines().any(|l| l.starts_with("recipe\tls -lah\t")));
        assert!(menu.lines().any(|l| l.starts_with("cmd\tls\t") && l.ends_with("\t1")));

        let pipe_menu = engine.raw_menu_tsv(true);
        assert!(pipe_menu.lines().any(|l| l.starts_with("recipe\twl-copy\t")));
        assert!(pipe_menu.lines().any(|l| l.starts_with("cmd\tjq\t")));

        let st_sudo = engine.raw_state_tsv("/tmp", "sudo");
        assert!(st_sudo.starts_with("META\t1\t0\t"));
        assert!(st_sudo.contains("SAFETY\tRunning with administrator"));

        let st_req = engine.raw_state_tsv("/tmp", "curl --request");
        assert!(st_req.contains("\tvalue\t--request\tDELETE|GET|HEAD|POST|PUT\t"));

        let flags_curl = engine.raw_items_tsv("/tmp", "curl", "flag");
        let req_line = flags_curl
            .lines()
            .find(|l| l.starts_with("--request\t"))
            .expect("curl --request flag present");
        assert!(req_line.contains("\t1\tDELETE|GET|HEAD|POST|PUT"));
    }

    #[test]
    fn test_secure_cache_dir_and_file_permissions() {
        let uid = current_uid();
        let fake_home = PathBuf::from(format!("/tmp/zsh-suggestd-cachetest-{}", std::process::id()));
        let _ = fs::remove_dir_all(&fake_home);
        let v1 = resolve_secure_cache_dir(Some(&fake_home.to_string_lossy()), uid);
        assert!(v1.starts_with(&fake_home));
        assert_eq!(
            fs::symlink_metadata(fake_home.join(".cache/zsh-suggestd"))
                .unwrap()
                .mode()
                & 0o777,
            0o700
        );
        assert_eq!(fs::symlink_metadata(&v1).unwrap().mode() & 0o777, 0o700);

        write_secure_cache_file(&v1, "ls", "META\tls\t\t0\t0\n");
        let fpath = v1.join("ls.tsv");
        assert_eq!(fs::symlink_metadata(&fpath).unwrap().mode() & 0o777, 0o600);
        assert!(read_secure_cache_file(&fpath, uid).is_some());

        let fallback = resolve_secure_cache_dir(None, uid);
        assert_eq!(
            fallback,
            PathBuf::from(format!("/tmp/zsh-suggestd-{uid}/cache/v1"))
        );
        let _ = fs::remove_dir_all(&fake_home);
    }
}
