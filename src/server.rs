use std::fs::{self, DirBuilder};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::Shutdown;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use crate::categories::category_by_index;
use crate::engine::SuggestEngine;
use crate::model::{sanitize_command_line, sanitize_field};

const MAX_REQUEST_BYTES: usize = 64 * 1024;
const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
const MAX_CONCURRENT_CLIENTS: usize = 64;

#[cfg(any(
    target_os = "macos",
    target_os = "freebsd",
    target_os = "dragonfly",
    target_os = "ios"
))]
type ModeT = u16;
#[cfg(not(any(
    target_os = "macos",
    target_os = "freebsd",
    target_os = "dragonfly",
    target_os = "ios"
)))]
type ModeT = u32;

extern "C" {
    fn getuid() -> u32;
    fn umask(mask: ModeT) -> ModeT;
}

pub fn current_uid() -> u32 {
    unsafe { getuid() }
}

pub fn verify_secure_existing_dir(dir: &Path, uid: u32) -> bool {
    let Ok(meta) = fs::symlink_metadata(dir) else {
        return false;
    };
    !meta.file_type().is_symlink()
        && meta.is_dir()
        && meta.uid() == uid
        && (meta.mode() & 0o077) == 0
}

pub fn ensure_secure_dir(dir: &Path, uid: u32) -> Result<(), String> {
    if let Err(e) = DirBuilder::new().mode(0o700).create(dir) {
        if e.kind() != std::io::ErrorKind::AlreadyExists {
            return Err(format!("failed to create {}: {e}", dir.display()));
        }
    }
    let meta = fs::symlink_metadata(dir)
        .map_err(|e| format!("failed to stat {}: {e}", dir.display()))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(format!("unsafe non-directory or symlink at {}", dir.display()));
    }
    if meta.uid() != uid {
        return Err(format!("directory {} not owned by uid {uid}", dir.display()));
    }
    if (meta.mode() & 0o077) != 0 {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("failed to chmod 0700 {}: {e}", dir.display()))?;
        let recheck = fs::symlink_metadata(dir)
            .map_err(|e| format!("failed to restat {}: {e}", dir.display()))?;
        if (recheck.mode() & 0o077) != 0 {
            return Err(format!("insecure permissions on {}", dir.display()));
        }
    }
    Ok(())
}

pub fn xdg_config_dir() -> Option<PathBuf> {
    if let Ok(cfg) = std::env::var("XDG_CONFIG_HOME") {
        let trimmed = cfg.trim();
        if !trimmed.is_empty() && Path::new(trimmed).is_absolute() {
            return Some(PathBuf::from(trimmed));
        }
    }
    std::env::var("HOME")
        .ok()
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .map(|h| PathBuf::from(h).join(".config"))
}

pub fn private_runtime_dir() -> Result<PathBuf, String> {
    let uid = current_uid();
    if let Ok(rt) = std::env::var("XDG_RUNTIME_DIR") {
        let trimmed = rt.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if verify_secure_existing_dir(&p, uid) {
                return Ok(p);
            }
        }
    }
    let fallback = PathBuf::from(format!("/tmp/zsh-suggestd-{uid}"));
    ensure_secure_dir(&fallback, uid)?;
    Ok(fallback)
}

pub fn socket_path_from(xdg_runtime_dir: Option<&str>, uid: u32) -> PathBuf {
    if let Some(rt) = xdg_runtime_dir {
        let trimmed = rt.trim();
        if !trimmed.is_empty() {
            let rt_path = Path::new(trimmed);
            if verify_secure_existing_dir(rt_path, uid) {
                return rt_path.join("zsh-suggestd.sock");
            }
        }
    }
    PathBuf::from(format!("/tmp/zsh-suggestd-{uid}/daemon.sock"))
}

pub fn socket_path() -> PathBuf {
    let uid = current_uid();
    let rt = std::env::var("XDG_RUNTIME_DIR").ok();
    socket_path_from(rt.as_deref(), uid)
}

struct ConnSlotGuard(Arc<AtomicUsize>);

impl Drop for ConnSlotGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

fn read_bounded_request(stream: &UnixStream, max_bytes: usize) -> Option<String> {
    let cloned = stream.try_clone().ok()?;
    let mut reader = BufReader::new(cloned).take((max_bytes + 1) as u64);
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() || line.len() > max_bytes {
        return None;
    }
    Some(line)
}

fn handle_client(mut stream: UnixStream, engine: &SuggestEngine, sock_label: &str) {
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(2000)));

    let Some(line) = read_bounded_request(&stream, MAX_REQUEST_BYTES) else {
        return;
    };
    let trimmed = line.trim_end_matches(['\r', '\n']);
    if trimmed.is_empty() {
        return;
    }

    let mut out = String::new();
    if trimmed == "STATUS" {
        let (cmds, specs, up) = engine.stats();
        out.push_str(&format!(
            "ok\tcommands={cmds}\tspecs_cached={specs}\tuptime_s={up}\tsocket={sock_label}\n"
        ));
    } else if trimmed == "RELOAD" {
        engine.reload();
        out.push_str("ok\treloaded\n");
    } else if let Some(rest) = trimmed.strip_prefix("SYNC_ENV\t") {
        let (path_str, fpath_str) = match rest.split_once('\t') {
            Some((p, f)) => (p, f),
            None => (rest, ""),
        };
        engine.sync_session_env(path_str, fpath_str);
        out.push_str("ok\n");
    } else if let Some(rest) = trimmed.strip_prefix("SYNC_ALIASES\t") {
        engine.sync_aliases(rest);
        out.push_str("ok\n");
    } else if let Some(rest) = trimmed.strip_prefix("SUGGEST\t") {
        if let Some((cwd, buf)) = rest.split_once('\t') {
            if let Some((full_buf, item, count)) = engine.query_suggest(cwd, buf) {
                out.push_str(&format!(
                    "{}\t{}\t{}\t{}\n",
                    sanitize_command_line(&full_buf),
                    sanitize_field(&item.desc),
                    item.kind.as_str(),
                    count
                ));
            }
        }
    } else if let Some(rest) = trimmed.strip_prefix("LIST\t") {
        if let Some((cwd, buf)) = rest.split_once('\t') {
            let items = engine.query_list(cwd, buf);
            for it in items.into_iter().take(250) {
                out.push_str(&format!(
                    "{}\t{}\t{}\t{}\n",
                    sanitize_field(&it.insert),
                    sanitize_field(&it.label),
                    it.kind.as_str(),
                    sanitize_field(&it.desc)
                ));
            }
        }
    } else if let Some(rest) = trimmed.strip_prefix("MENU\t") {
        let (cat, mode) = match rest.split_once('\t') {
            Some((c, m)) => (c.trim(), m.trim()),
            None => (rest.trim(), "all"),
        };
        let pipe_only = mode.eq_ignore_ascii_case("pipe");
        out = engine.format_menu_rows(cat, pipe_only);
    } else if let Some(rest) = trimmed.strip_prefix("PREVIEW\t") {
        let mut parts = rest.splitn(3, '\t');
        let cwd = parts.next().unwrap_or("/tmp");
        let cmd = parts.next().unwrap_or("");
        let sub = parts.next().filter(|s| !s.is_empty());
        out = engine.format_preview(cwd, cmd, sub);
    } else if let Some(rest) = trimmed.strip_prefix("TAB\t") {
        let (idx_s, mode) = match rest.split_once('\t') {
            Some((i, m)) => (i.trim(), m.trim()),
            None => (rest.trim(), "all"),
        };
        let idx = idx_s.parse::<usize>().unwrap_or(0);
        let pipe_only = mode.eq_ignore_ascii_case("pipe");
        let cat = category_by_index(idx);
        let label = engine.category_label(idx, pipe_only);
        let header = engine.format_tab_header(idx, pipe_only);
        out = format!("{cat}\n{label}\n{header}\n");
    } else if let Some(rest) = trimmed.strip_prefix("ACTIONS\t") {
        let mut parts = rest.splitn(3, '\t');
        let cwd = parts.next().unwrap_or("/tmp");
        let prev = parts.next().unwrap_or("");
        let buf = parts.next().unwrap_or("");
        let prev_opt = if prev.is_empty() { None } else { Some(prev) };
        out = engine.format_builder_actions(cwd, buf, prev_opt);
    } else if let Some(buf) = trimmed.strip_prefix("EXPLAIN\t") {
        out = engine.explain_command(buf);
        if !out.is_empty() {
            out.push('\n');
        }
    } else if let Some(buf) = trimmed.strip_prefix("SAFETY\t") {
        out = engine.safety_check(buf);
        if !out.is_empty() {
            out.push('\n');
        }
    } else if let Some(rest) = trimmed.strip_prefix("STYLED_LIST\t") {
        let mut parts = rest.splitn(3, '\t');
        let cwd = parts.next().unwrap_or("/tmp");
        let kind = parts.next().unwrap_or("flag");
        let buf = parts.next().unwrap_or("");
        out = engine.format_styled_list(cwd, buf, kind);
    } else if let Some(mode) = trimmed.strip_prefix("RAW_MENU\t") {
        out = engine.raw_menu_tsv(mode.trim().eq_ignore_ascii_case("pipe"));
    } else if let Some(rest) = trimmed.strip_prefix("RAW_ITEMS\t") {
        let mut parts = rest.splitn(3, '\t');
        let cwd = parts.next().unwrap_or("/tmp");
        let kind = parts.next().unwrap_or("flag");
        let buf = parts.next().unwrap_or("");
        out = engine.raw_items_tsv(cwd, buf, kind);
    } else if let Some(rest) = trimmed.strip_prefix("RAW_STATE\t") {
        let mut parts = rest.splitn(2, '\t');
        let cwd = parts.next().unwrap_or("/tmp");
        let buf = parts.next().unwrap_or("");
        out = engine.raw_state_tsv(cwd, buf);
    }

    let _ = stream.write_all(out.as_bytes());
    let _ = stream.flush();
    let _ = stream.shutdown(Shutdown::Both);
}

pub fn bind_secure_socket(sock: &Path, uid: u32) -> Result<(UnixListener, Option<fs::File>), String> {
    let parent = sock
        .parent()
        .ok_or_else(|| format!("socket path has no parent: {}", sock.display()))?;
    ensure_secure_dir(parent, uid)?;

    let lock_path = parent.join("zsh-suggestd.lock");
    let lock_file = match fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(&lock_path)
    {
        Ok(f) => {
            use std::os::fd::AsRawFd;
            extern "C" {
                fn flock(fd: std::ffi::c_int, operation: std::ffi::c_int) -> std::ffi::c_int;
            }
            const LOCK_EX: std::ffi::c_int = 2;
            const LOCK_NB: std::ffi::c_int = 4;
            if unsafe { flock(f.as_raw_fd(), LOCK_EX | LOCK_NB) } != 0 {
                return Err(format!("another daemon already holds {}", lock_path.display()));
            }
            Some(f)
        }
        Err(_) => None,
    };

    if let Ok(meta) = fs::symlink_metadata(sock) {
        if meta.file_type().is_symlink() || !meta.file_type().is_socket() {
            return Err(format!(
                "refusing unsafe symlink or non-socket at {}",
                sock.display()
            ));
        }
        if meta.uid() != uid {
            return Err(format!(
                "refusing socket not owned by uid {uid} at {}",
                sock.display()
            ));
        }
        if UnixStream::connect(sock).is_ok() {
            return Err(format!("daemon already listening on {}", sock.display()));
        }
        fs::remove_file(sock)
            .map_err(|e| format!("failed removing stale socket {}: {e}", sock.display()))?;
    }

    let prev_mask = unsafe { umask(0o177) };
    let bind_res = UnixListener::bind(sock);
    unsafe { umask(prev_mask) };
    let listener = bind_res.map_err(|e| format!("failed to bind {}: {e}", sock.display()))?;
    fs::set_permissions(sock, fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("failed setting 0600 on {}: {e}", sock.display()))?;

    Ok((listener, lock_file))
}

pub fn run_daemon() -> Result<(), String> {
    let uid = current_uid();
    let sock = socket_path();
    let (listener, _lock_guard) = bind_secure_socket(&sock, uid)?;

    let sock_label = sanitize_field(&sock.to_string_lossy());
    let engine = Arc::new(SuggestEngine::new());
    let active_clients = Arc::new(AtomicUsize::new(0));

    // Pre-warm common programs in the background after socket is bound
    let warm_engine = Arc::clone(&engine);
    thread::spawn(move || {
        warm_engine.warm_common_tools();
    });

    // Periodic PATH/spec index refresh every 120 seconds
    let refresh_engine = Arc::clone(&engine);
    thread::spawn(move || loop {
        thread::sleep(Duration::from_secs(120));
        refresh_engine.refresh_index_only();
    });

    for conn in listener.incoming() {
        match conn {
            Ok(stream) => {
                let prev = active_clients.fetch_add(1, Ordering::AcqRel);
                if prev >= MAX_CONCURRENT_CLIENTS {
                    active_clients.fetch_sub(1, Ordering::AcqRel);
                    drop(stream);
                    continue;
                }
                let counter = Arc::clone(&active_clients);
                let eng = Arc::clone(&engine);
                let lbl = sock_label.clone();
                thread::spawn(move || {
                    let _slot = ConnSlotGuard(counter);
                    handle_client(stream, &eng, &lbl);
                });
            }
            Err(_) => {
                thread::sleep(Duration::from_millis(10));
            }
        }
    }

    Ok(())
}

pub fn verify_safe_socket_target(sock: &Path, uid: u32) -> bool {
    let Some(parent) = sock.parent() else {
        return false;
    };
    if !verify_secure_existing_dir(parent, uid) {
        return false;
    }
    let Ok(meta) = fs::symlink_metadata(sock) else {
        return false;
    };
    !meta.file_type().is_symlink()
        && meta.file_type().is_socket()
        && meta.uid() == uid
        && (meta.mode() & 0o077) == 0
}

pub fn query_socket_at(sock: &Path, uid: u32, request: &str) -> Option<String> {
    if !verify_safe_socket_target(sock, uid) {
        return None;
    }
    let mut stream = UnixStream::connect(sock).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(1200)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    stream.write_all(request.as_bytes()).ok()?;
    if !request.ends_with('\n') {
        stream.write_all(b"\n").ok()?;
    }
    let _ = stream.flush();
    let _ = stream.shutdown(Shutdown::Write);

    let mut resp = String::new();
    let mut limited = (&stream).take((MAX_RESPONSE_BYTES + 1) as u64);
    limited.read_to_string(&mut resp).ok()?;
    if resp.len() > MAX_RESPONSE_BYTES {
        return None;
    }
    Some(resp)
}

pub fn query_socket(request: &str) -> Option<String> {
    let sock = socket_path();
    query_socket_at(&sock, current_uid(), request)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_socket_path_rejects_empty_or_untrusted_runtime_dir() {
        let uid = current_uid();
        let expected_fallback = PathBuf::from(format!("/tmp/zsh-suggestd-{uid}/daemon.sock"));
        assert_eq!(socket_path_from(None, uid), expected_fallback);
        assert_eq!(socket_path_from(Some(""), uid), expected_fallback);
        assert_eq!(socket_path_from(Some("/tmp"), uid), expected_fallback);

        let base = PathBuf::from(format!("/tmp/zsh-suggestd-socktest-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        ensure_secure_dir(&base, uid).unwrap();
        assert_eq!(
            socket_path_from(Some(&base.to_string_lossy()), uid),
            base.join("zsh-suggestd.sock")
        );

        let sym = PathBuf::from(format!("/tmp/zsh-suggestd-socksym-{}", std::process::id()));
        let _ = fs::remove_file(&sym);
        std::os::unix::fs::symlink(&base, &sym).unwrap();
        assert_eq!(
            socket_path_from(Some(&sym.to_string_lossy()), uid),
            expected_fallback
        );
        let _ = fs::remove_file(&sym);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_bind_verify_and_bounded_socket_reads() {
        let uid = current_uid();
        let dir = PathBuf::from(format!("/tmp/zsh-suggestd-srvtest-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let sock = dir.join("daemon.sock");

        let (listener, _lock) = bind_secure_socket(&sock, uid).unwrap();
        assert!(verify_safe_socket_target(&sock, uid));
        let dir_meta = fs::symlink_metadata(&dir).unwrap();
        assert_eq!(dir_meta.mode() & 0o777, 0o700);
        let sock_meta = fs::symlink_metadata(&sock).unwrap();
        assert_eq!(sock_meta.mode() & 0o777, 0o600);

        let handle = thread::spawn(move || {
            let (srv, _) = listener.accept().unwrap();
            let req = read_bounded_request(&srv, MAX_REQUEST_BYTES);
            assert!(req.is_none()); // oversized line rejected
            let _ = srv.shutdown(Shutdown::Both);
        });

        let mut cli = UnixStream::connect(&sock).unwrap();
        let oversized = vec![b'a'; MAX_REQUEST_BYTES + 128];
        let _ = cli.write_all(&oversized);
        let _ = cli.write_all(b"\n");
        let _ = cli.shutdown(Shutdown::Write);
        handle.join().unwrap();

        let _ = fs::remove_dir_all(&dir);
    }
}
