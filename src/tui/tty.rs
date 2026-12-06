use std::ffi::{c_int, c_ulong};
#[cfg(any(
    target_os = "macos",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly",
    target_os = "ios"
))]
use std::ffi::c_uint;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::mem::MaybeUninit;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

const TCSANOW: c_int = 0;
const POLLIN: i16 = 1;

#[cfg(all(
    target_os = "linux",
    not(any(target_arch = "mips", target_arch = "mips64", target_arch = "powerpc", target_arch = "powerpc64", target_arch = "sparc", target_arch = "sparc64"))
))]
const TIOCGWINSZ: c_ulong = 0x5413;
#[cfg(not(all(
    target_os = "linux",
    not(any(target_arch = "mips", target_arch = "mips64", target_arch = "powerpc", target_arch = "powerpc64", target_arch = "sparc", target_arch = "sparc64"))
)))]
const TIOCGWINSZ: c_ulong = 0x4008_7468;

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64", target_arch = "arm", target_arch = "riscv64", target_arch = "loongarch64", target_arch = "s390x")
))]
const O_NOCTTY: c_int = 0x100;
#[cfg(all(
    target_os = "linux",
    not(any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64", target_arch = "arm", target_arch = "riscv64", target_arch = "loongarch64", target_arch = "s390x"))
))]
const O_NOCTTY: c_int = 0;
#[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd", target_os = "dragonfly"))]
const O_NOCTTY: c_int = 0x20000;
#[cfg(any(target_os = "openbsd", target_os = "netbsd"))]
const O_NOCTTY: c_int = 0x8000;
#[cfg(not(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "ios",
    target_os = "freebsd",
    target_os = "dragonfly",
    target_os = "openbsd",
    target_os = "netbsd"
)))]
const O_NOCTTY: c_int = 0;

#[cfg(any(
    target_os = "macos",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly",
    target_os = "ios"
))]
type NfdsT = c_uint;
#[cfg(not(any(
    target_os = "macos",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly",
    target_os = "ios"
)))]
type NfdsT = c_ulong;

const SIGHUP: c_int = 1;
const SIGINT: c_int = 2;
const SIGQUIT: c_int = 3;
const SIGTERM: c_int = 15;
const SIGWINCH: c_int = 28;

type SigHandler = usize;
const SIG_DFL: SigHandler = 0;
const SIG_IGN: SigHandler = 1;
const SIG_ERR: SigHandler = usize::MAX;

const RESTORE_SEQ: &[u8] = b"\x1b[?2004l\x1b[?2026l\x1b[?1006l\x1b[?1000l\x1b[?25h\x1b[?1049l";

#[cfg(any(target_os = "macos", target_os = "ios"))]
#[repr(C)]
#[derive(Clone, Copy, Default)]
#[allow(dead_code)]
struct Termios {
    c_iflag: u64,
    c_oflag: u64,
    c_cflag: u64,
    c_lflag: u64,
    c_cc: [u8; 20],
    c_ispeed: u64,
    c_ospeed: u64,
}

#[cfg(any(target_os = "freebsd", target_os = "openbsd", target_os = "netbsd", target_os = "dragonfly"))]
#[repr(C)]
#[derive(Clone, Copy, Default)]
#[allow(dead_code)]
struct Termios {
    c_iflag: u32,
    c_oflag: u32,
    c_cflag: u32,
    c_lflag: u32,
    c_cc: [u8; 20],
    c_ispeed: i32,
    c_ospeed: i32,
}

#[cfg(all(target_os = "linux", not(any(target_arch = "powerpc", target_arch = "powerpc64", target_arch = "sparc", target_arch = "sparc64", target_arch = "mips", target_arch = "mips64"))))]
#[repr(C)]
#[derive(Clone, Copy, Default)]
#[allow(dead_code)]
struct Termios {
    c_iflag: u32,
    c_oflag: u32,
    c_cflag: u32,
    c_lflag: u32,
    c_line: u8,
    c_cc: [u8; 32],
    c_ispeed: u32,
    c_ospeed: u32,
}

#[cfg(not(any(
    all(target_os = "linux", not(any(target_arch = "powerpc", target_arch = "powerpc64", target_arch = "sparc", target_arch = "sparc64", target_arch = "mips", target_arch = "mips64"))),
    target_os = "macos",
    target_os = "ios",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly"
)))]
#[repr(C, align(8))]
#[derive(Clone, Copy)]
struct Termios {
    raw: [u8; 96],
}

#[cfg(not(any(
    all(target_os = "linux", not(any(target_arch = "powerpc", target_arch = "powerpc64", target_arch = "sparc", target_arch = "sparc64", target_arch = "mips", target_arch = "mips64"))),
    target_os = "macos",
    target_os = "ios",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly"
)))]
impl Default for Termios {
    fn default() -> Self {
        Self { raw: [0; 96] }
    }
}

#[cfg(target_os = "macos")]
const _: () = {
    assert!(std::mem::size_of::<Termios>() == 72);
    assert!(std::mem::align_of::<Termios>() == 8);
};

#[cfg(target_os = "linux")]
const _: () = {
    assert!(std::mem::size_of::<Termios>() == 60);
    assert!(std::mem::align_of::<Termios>() == 4);
};

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct WinSize {
    rows: u16,
    cols: u16,
    xpixel: u16,
    ypixel: u16,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct PollFd {
    fd: c_int,
    events: i16,
    revents: i16,
}

extern "C" {
    fn tcgetattr(fd: c_int, termios_p: *mut Termios) -> c_int;
    fn tcsetattr(fd: c_int, optional_actions: c_int, termios_p: *const Termios) -> c_int;
    fn cfmakeraw(termios_p: *mut Termios);
    #[cfg(all(target_os = "linux", target_env = "musl"))]
    fn ioctl(fd: c_int, request: c_int, ...) -> c_int;
    #[cfg(not(all(target_os = "linux", target_env = "musl")))]
    fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
    fn poll(fds: *mut PollFd, nfds: NfdsT, timeout: c_int) -> c_int;
    fn signal(sig: c_int, handler: SigHandler) -> SigHandler;
    fn raise(sig: c_int) -> c_int;
    fn write(fd: c_int, buf: *const u8, count: usize) -> isize;
}

static ACTIVE_TTY_FD: AtomicI32 = AtomicI32::new(-1);
static RESIZED: AtomicBool = AtomicBool::new(false);
static mut SAVED_TERMIOS: MaybeUninit<Termios> = MaybeUninit::uninit();

unsafe extern "C" fn winch_handler(_sig: c_int) {
    RESIZED.store(true, Ordering::Release);
}

unsafe extern "C" fn tty_signal_handler(sig: c_int) {
    let fd = ACTIVE_TTY_FD.swap(-1, Ordering::AcqRel);
    if fd >= 0 {
        let _ = write(fd, RESTORE_SEQ.as_ptr(), RESTORE_SEQ.len());
        let saved_ptr = std::ptr::addr_of!(SAVED_TERMIOS).cast::<Termios>();
        tcsetattr(fd, TCSANOW, saved_ptr);
    }
    signal(sig, SIG_DFL);
    raise(sig);
}

fn install_signal_handlers() -> [(c_int, SigHandler); 5] {
    let sigs = [SIGINT, SIGTERM, SIGHUP, SIGQUIT];
    let mut prev = [(0, SIG_ERR); 5];
    for (i, &sig) in sigs.iter().enumerate() {
        let old = unsafe { signal(sig, tty_signal_handler as *const () as SigHandler) };
        if old == SIG_IGN {
            // Preserve inherited SIG_IGN (e.g., nohup SIGHUP)
            unsafe { signal(sig, SIG_IGN) };
        }
        prev[i] = (sig, old);
    }
    let old_winch = unsafe { signal(SIGWINCH, winch_handler as *const () as SigHandler) };
    if old_winch == SIG_IGN {
        unsafe { signal(SIGWINCH, SIG_IGN) };
    }
    prev[4] = (SIGWINCH, old_winch);
    prev
}

fn restore_signal_handlers(prev: &[(c_int, SigHandler); 5]) {
    for &(sig, old) in prev {
        if old != SIG_ERR && old != SIG_IGN {
            unsafe {
                signal(sig, old);
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputEvent {
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Home,
    End,
    Enter,
    Tab,
    ShiftTab,
    Backspace,
    Delete,
    Esc,
    CtrlA,
    CtrlC,
    CtrlE,
    CtrlR,
    CtrlU,
    CtrlW,
    CtrlZ,
    Char(char),
    MouseClick { col: u16, row: u16 },
    ScrollUp,
    ScrollDown,
    Resize,
    Ignored,
}

pub struct Tty {
    file: File,
    orig_termios: Termios,
    active: bool,
    in_paste: bool,
    sync_output: bool,
    #[allow(dead_code)]
    mouse_enabled: bool,
    prev_handlers: [(c_int, SigHandler); 5],
    buf: Vec<u8>,
}

impl Tty {
    pub fn open() -> io::Result<Self> {
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(O_NOCTTY)
            .open("/dev/tty")?;
        let fd = file.as_raw_fd();

        let term = std::env::var("TERM").unwrap_or_default().to_ascii_lowercase();
        let basic_term = matches!(term.as_str(), "dumb" | "linux" | "vt100" | "vt220" | "vt52" | "cons25");
        let sync_output = !basic_term;
        let mouse_enabled = !basic_term;

        let mut orig = Termios::default();
        if unsafe { tcgetattr(fd, &mut orig) } != 0 {
            return Err(io::Error::last_os_error());
        }

        // Publish saved termios & fd before installing signal handlers and switching raw mode
        unsafe {
            std::ptr::write(std::ptr::addr_of_mut!(SAVED_TERMIOS), MaybeUninit::new(orig));
        }
        ACTIVE_TTY_FD.store(fd, Ordering::Release);
        RESIZED.store(false, Ordering::Release);
        let prev_handlers = install_signal_handlers();

        let mut raw = orig;
        unsafe {
            cfmakeraw(&mut raw);
            if tcsetattr(fd, TCSANOW, &raw) != 0 {
                let err = io::Error::last_os_error();
                ACTIVE_TTY_FD.store(-1, Ordering::Release);
                restore_signal_handlers(&prev_handlers);
                return Err(err);
            }
        }

        // Alt screen, hide cursor, optional mouse tracking, bracketed paste
        if mouse_enabled {
            let _ = file.write_all(b"\x1b[?1049h\x1b[?25l\x1b[?1000h\x1b[?1006h\x1b[?2004h");
        } else {
            let _ = file.write_all(b"\x1b[?1049h\x1b[?25l\x1b[?2004h");
        }
        let _ = file.flush();

        Ok(Self {
            file,
            orig_termios: orig,
            active: true,
            in_paste: false,
            sync_output,
            mouse_enabled,
            prev_handlers,
            buf: Vec::with_capacity(256),
        })
    }

    pub fn size(&self) -> (u16, u16) {
        let mut ws = WinSize::default();
        #[cfg(all(target_os = "linux", target_env = "musl"))]
        let req = TIOCGWINSZ as c_int;
        #[cfg(not(all(target_os = "linux", target_env = "musl")))]
        let req = TIOCGWINSZ;
        let rc = unsafe { ioctl(self.file.as_raw_fd(), req, &mut ws as *mut WinSize) };
        if rc == 0 && ws.cols > 0 && ws.rows > 0 {
            (ws.cols, ws.rows)
        } else {
            (80, 24)
        }
    }

    pub fn write_frame(&mut self, frame: &str) -> io::Result<()> {
        if self.sync_output {
            let mut payload = String::with_capacity(frame.len() + 20);
            payload.push_str("\x1b[?2026h");
            payload.push_str(frame);
            payload.push_str("\x1b[?2026l");
            self.file.write_all(payload.as_bytes())?;
        } else {
            self.file.write_all(frame.as_bytes())?;
        }
        self.file.flush()
    }

    fn wait_readable(&self, timeout_ms: i32) -> bool {
        let mut pfd = PollFd {
            fd: self.file.as_raw_fd(),
            events: POLLIN,
            revents: 0,
        };
        let rc = unsafe { poll(&mut pfd as *mut PollFd, 1, timeout_ms) };
        rc > 0 && (pfd.revents & POLLIN) != 0
    }

    fn read_more(&mut self) -> usize {
        let mut tmp = [0u8; 256];
        match self.file.read(&mut tmp) {
            Ok(n) if n > 0 => {
                self.buf.extend_from_slice(&tmp[..n]);
                n
            }
            _ => 0,
        }
    }

    pub fn poll_event(&mut self, timeout_ms: i32) -> Option<InputEvent> {
        loop {
            if RESIZED.swap(false, Ordering::AcqRel) {
                return Some(InputEvent::Resize);
            }
            if self.buf.is_empty() {
                if !self.wait_readable(timeout_ms) {
                    if RESIZED.swap(false, Ordering::AcqRel) {
                        return Some(InputEvent::Resize);
                    }
                    return None;
                }
                if self.read_more() == 0 {
                    if RESIZED.swap(false, Ordering::AcqRel) {
                        return Some(InputEvent::Resize);
                    }
                    return None;
                }
            }

            if self.buf.len() == 1 && self.buf[0] == 0x1b && self.wait_readable(25) {
                self.read_more();
            }

            let ev = take_event_with_paste(&mut self.buf, &mut self.in_paste);
            match ev {
                Some(InputEvent::Ignored) => continue,
                Some(other) => return Some(other),
                None => {
                    // Partial multibyte UTF-8 or incomplete CSI sequence: try waiting briefly
                    if self.wait_readable(25) && self.read_more() > 0 {
                        continue;
                    }
                    // Unrecognized incomplete prefix -> treat standalone ESC cleanly or drop
                    if self.buf.first() == Some(&0x1b) {
                        self.buf.drain(..1);
                        return Some(InputEvent::Esc);
                    }
                    self.buf.clear();
                    return None;
                }
            }
        }
    }
}

impl Drop for Tty {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        self.active = false;
        ACTIVE_TTY_FD.store(-1, Ordering::Release);
        let _ = self.file.write_all(RESTORE_SEQ);
        let _ = self.file.flush();
        unsafe {
            tcsetattr(self.file.as_raw_fd(), TCSANOW, &self.orig_termios);
        }
        restore_signal_handlers(&self.prev_handlers);
    }
}

fn parse_sgr_mouse(seq: &str) -> InputEvent {
    let is_press = seq.ends_with('M');
    let body = &seq[1..seq.len().saturating_sub(1)];
    let mut parts = body.split(';');
    let Some(cb) = parts.next().and_then(|s| s.parse::<u16>().ok()) else {
        return InputEvent::Ignored;
    };
    let Some(cx) = parts.next().and_then(|s| s.parse::<u16>().ok()) else {
        return InputEvent::Ignored;
    };
    let Some(cy) = parts.next().and_then(|s| s.parse::<u16>().ok()) else {
        return InputEvent::Ignored;
    };

    if cb == 64 {
        return InputEvent::ScrollUp;
    }
    if cb == 65 {
        return InputEvent::ScrollDown;
    }
    // Left click press only (button == 0, no drag bit 32, 'M')
    if is_press && (cb & 0b1110_0011) == 0 {
        return InputEvent::MouseClick { col: cx, row: cy };
    }
    InputEvent::Ignored
}

fn map_key_with_mod(cp: u32, mod_val: u32) -> InputEvent {
    let mod_bits = mod_val.saturating_sub(1);
    let ctrl = (mod_bits & 4) != 0;
    let alt = (mod_bits & 2) != 0;
    let shift = (mod_bits & 1) != 0;

    if ctrl && !alt {
        return match cp {
            97 | 65 => InputEvent::CtrlA,
            99 | 67 => InputEvent::CtrlC,
            101 | 69 => InputEvent::CtrlE,
            114 | 82 => InputEvent::CtrlR,
            117 | 85 => InputEvent::CtrlU,
            119 | 87 => InputEvent::CtrlW,
            122 | 90 => InputEvent::CtrlZ,
            _ => InputEvent::Ignored,
        };
    }

    match cp {
        13 => InputEvent::Enter,
        27 => InputEvent::Esc,
        9 => {
            if shift {
                InputEvent::ShiftTab
            } else {
                InputEvent::Tab
            }
        }
        127 | 8 => InputEvent::Backspace,
        _ if !ctrl && !alt => {
            if let Some(ch) = char::from_u32(cp) {
                if !ch.is_control() {
                    return InputEvent::Char(ch);
                }
            }
            InputEvent::Ignored
        }
        _ => InputEvent::Ignored,
    }
}

fn parse_csi_event(params: &str) -> InputEvent {
    if params.starts_with('<') {
        return parse_sgr_mouse(params);
    }

    // Kitty keyboard protocol: CSI <codepoint>[;<modifiers>] u
    if let Some(body) = params.strip_suffix('u') {
        let mut parts = body.split(';');
        let cp_s = parts.next().unwrap_or("").split(':').next().unwrap_or("");
        let mod_s = parts.next().unwrap_or("1").split(':').next().unwrap_or("1");
        if let Ok(cp) = cp_s.parse::<u32>() {
            let mod_val = mod_s.parse::<u32>().unwrap_or(1);
            return map_key_with_mod(cp, mod_val);
        }
        return InputEvent::Ignored;
    }

    if let Some(body) = params.strip_suffix('~') {
        let mut parts = body.split(';');
        let code = parts.next().unwrap_or("");
        // xterm modifyOtherKeys: 27;<mod>;<codepoint>~
        if code == "27" {
            if let (Some(mod_s), Some(cp_s)) = (parts.next(), parts.next()) {
                if let (Ok(mod_val), Ok(cp)) = (mod_s.parse::<u32>(), cp_s.parse::<u32>()) {
                    return map_key_with_mod(cp, mod_val);
                }
            }
            return InputEvent::Ignored;
        }
        return match code {
            "1" | "7" => InputEvent::Home,
            "4" | "8" => InputEvent::End,
            "3" => InputEvent::Delete,
            "5" => InputEvent::PageUp,
            "6" => InputEvent::PageDown,
            _ => InputEvent::Ignored,
        };
    }

    if let Some(last) = params.bytes().last() {
        if params == "Z" {
            return InputEvent::ShiftTab;
        }
        if params.len() == 1 || params.starts_with("1;") {
            return match last {
                b'A' => InputEvent::Up,
                b'B' => InputEvent::Down,
                b'C' => InputEvent::Right,
                b'D' => InputEvent::Left,
                b'H' => InputEvent::Home,
                b'F' => InputEvent::End,
                _ => InputEvent::Ignored,
            };
        }
    }

    InputEvent::Ignored
}

#[cfg(test)]
pub fn take_event_from_buf(buf: &mut Vec<u8>) -> Option<InputEvent> {
    let mut in_paste = false;
    take_event_with_paste(buf, &mut in_paste)
}

pub fn take_event_with_paste(buf: &mut Vec<u8>, in_paste: &mut bool) -> Option<InputEvent> {
    if buf.is_empty() {
        return None;
    }

    let b0 = buf[0];
    if b0 == 0x1b {
        if buf.len() == 1 {
            buf.drain(..1);
            return Some(InputEvent::Esc);
        }
        let b1 = buf[1];
        if b1 == b'[' {
            // Legacy X10 mouse packet: \x1b[M<cb><cx><cy>
            if buf.len() >= 3 && buf[2] == b'M' {
                if buf.len() < 6 {
                    return None;
                }
                let cb = buf[3];
                let cx = buf[4];
                let cy = buf[5];
                buf.drain(..6);
                if *in_paste {
                    return Some(InputEvent::Ignored);
                }
                let btn = cb.saturating_sub(32);
                let col = cx.saturating_sub(32) as u16;
                let row = cy.saturating_sub(32) as u16;
                return Some(if btn == 64 {
                    InputEvent::ScrollUp
                } else if btn == 65 {
                    InputEvent::ScrollDown
                } else if (btn & 0b0010_0011) == 0 && col > 0 && row > 0 {
                    InputEvent::MouseClick { col, row }
                } else {
                    InputEvent::Ignored
                });
            }

            // Find CSI final byte (0x40..=0x7E)
            let mut end_idx = None;
            for (idx, &b) in buf.iter().enumerate().skip(2) {
                if (0x40..=0x7e).contains(&b) {
                    end_idx = Some(idx);
                    break;
                }
            }
            let Some(end) = end_idx else {
                // Incomplete CSI unless unreasonably long
                if buf.len() > 64 {
                    buf.drain(..1);
                    return Some(InputEvent::Esc);
                }
                return None;
            };
            let params = String::from_utf8_lossy(&buf[2..=end]).to_string();
            buf.drain(..=end);

            if params == "200~" {
                *in_paste = true;
                return Some(InputEvent::Ignored);
            }
            if params == "201~" {
                *in_paste = false;
                return Some(InputEvent::Ignored);
            }
            if *in_paste {
                return Some(InputEvent::Ignored);
            }
            return Some(parse_csi_event(&params));
        }
        if *in_paste {
            buf.drain(..1);
            return Some(InputEvent::Ignored);
        }
        if b1 == b'O' {
            if buf.len() < 3 {
                return None;
            }
            let b2 = buf[2];
            buf.drain(..3);
            return Some(match b2 {
                b'A' => InputEvent::Up,
                b'B' => InputEvent::Down,
                b'C' => InputEvent::Right,
                b'D' => InputEvent::Left,
                b'H' => InputEvent::Home,
                b'F' => InputEvent::End,
                _ => InputEvent::Ignored,
            });
        }
        // Alt+<key>
        buf.drain(..2);
        return Some(InputEvent::Ignored);
    }

    if *in_paste {
        match b0 {
            0x03 => {
                buf.drain(..1);
                return Some(InputEvent::CtrlC);
            }
            0x0a | 0x0d => {
                buf.drain(..1);
                return Some(InputEvent::Char(' '));
            }
            0x00..=0x1f | 0x7f => {
                buf.drain(..1);
                return Some(InputEvent::Ignored);
            }
            _ => {}
        }
    }

    match b0 {
        0x01 => {
            buf.drain(..1);
            Some(InputEvent::CtrlA)
        }
        0x03 => {
            buf.drain(..1);
            Some(InputEvent::CtrlC)
        }
        0x05 => {
            buf.drain(..1);
            Some(InputEvent::CtrlE)
        }
        0x09 => {
            buf.drain(..1);
            Some(InputEvent::Tab)
        }
        0x0a | 0x0d => {
            buf.drain(..1);
            Some(InputEvent::Enter)
        }
        0x12 => {
            buf.drain(..1);
            Some(InputEvent::CtrlR)
        }
        0x15 => {
            buf.drain(..1);
            Some(InputEvent::CtrlU)
        }
        0x17 => {
            buf.drain(..1);
            Some(InputEvent::CtrlW)
        }
        0x1a => {
            buf.drain(..1);
            Some(InputEvent::CtrlZ)
        }
        0x08 | 0x7f => {
            buf.drain(..1);
            Some(InputEvent::Backspace)
        }
        0x00..=0x1f => {
            buf.drain(..1);
            Some(InputEvent::Ignored)
        }
        0x20..=0x7e => {
            buf.drain(..1);
            Some(InputEvent::Char(b0 as char))
        }
        _ => {
            let need = if (b0 & 0xe0) == 0xc0 {
                2
            } else if (b0 & 0xf0) == 0xe0 {
                3
            } else if (b0 & 0xf8) == 0xf0 {
                4
            } else {
                buf.drain(..1);
                return Some(InputEvent::Ignored);
            };
            if buf.len() < need {
                return None;
            }
            let s = String::from_utf8_lossy(&buf[..need]).to_string();
            buf.drain(..need);
            if let Some(ch) = s.chars().next() {
                Some(InputEvent::Char(ch))
            } else {
                Some(InputEvent::Ignored)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_sgr_mouse_and_escape_keys() {
        let mut buf = b"\x1b[<0;15;8M\x1b[<0;15;8m\x1b[<64;10;5M\x1b[<65;10;5M".to_vec();
        assert_eq!(
            take_event_from_buf(&mut buf),
            Some(InputEvent::MouseClick { col: 15, row: 8 })
        );
        assert_eq!(take_event_from_buf(&mut buf), Some(InputEvent::Ignored));
        assert_eq!(take_event_from_buf(&mut buf), Some(InputEvent::ScrollUp));
        assert_eq!(take_event_from_buf(&mut buf), Some(InputEvent::ScrollDown));
        assert!(buf.is_empty());

        let mut keys = b"\x1b[A\x1b[B\x1b[Z\x12\x05\x1b".to_vec();
        assert_eq!(take_event_from_buf(&mut keys), Some(InputEvent::Up));
        assert_eq!(take_event_from_buf(&mut keys), Some(InputEvent::Down));
        assert_eq!(take_event_from_buf(&mut keys), Some(InputEvent::ShiftTab));
        assert_eq!(take_event_from_buf(&mut keys), Some(InputEvent::CtrlR));
        assert_eq!(take_event_from_buf(&mut keys), Some(InputEvent::CtrlE));
        assert_eq!(take_event_from_buf(&mut keys), Some(InputEvent::Esc));
        assert!(keys.is_empty());

        let mut utf = "★a".as_bytes().to_vec();
        assert_eq!(take_event_from_buf(&mut utf), Some(InputEvent::Char('★')));
        assert_eq!(take_event_from_buf(&mut utf), Some(InputEvent::Char('a')));
    }

    #[test]
    fn bracketed_paste_neutralizes_enter_and_ctrl_r() {
        let mut buf = b"\x1b[200~echo hi\n\x12\x1b[201~\r".to_vec();
        let mut in_paste = false;
        let mut events = Vec::new();
        while !buf.is_empty() {
            if let Some(ev) = take_event_with_paste(&mut buf, &mut in_paste) {
                if ev != InputEvent::Ignored {
                    events.push(ev);
                }
            } else {
                break;
            }
        }
        assert!(!in_paste);
        assert_eq!(
            events,
            vec![
                InputEvent::Char('e'),
                InputEvent::Char('c'),
                InputEvent::Char('h'),
                InputEvent::Char('o'),
                InputEvent::Char(' '),
                InputEvent::Char('h'),
                InputEvent::Char('i'),
                InputEvent::Char(' '),
                InputEvent::Enter,
            ]
        );
    }

    #[test]
    fn termios_and_o_noctty_layout() {
        #[cfg(target_os = "macos")]
        {
            assert_eq!(std::mem::size_of::<Termios>(), 72);
            assert_eq!(std::mem::align_of::<Termios>(), 8);
            assert_eq!(O_NOCTTY, 0x20000);
            assert_eq!(TIOCGWINSZ, 0x4008_7468);
        }
        #[cfg(target_os = "linux")]
        {
            assert_eq!(std::mem::size_of::<Termios>(), 60);
            assert_eq!(std::mem::align_of::<Termios>(), 4);
            assert_eq!(O_NOCTTY, 0x100);
            assert_eq!(TIOCGWINSZ, 0x5413);
        }
    }

    #[test]
    fn parse_kitty_modify_other_keys_and_x10_mouse() {
        let mut kitty = b"\x1b[13u\x1b[27u\x1b[9;2u\x1b[114;5u\x1b[101;5u\x1b[127u".to_vec();
        assert_eq!(take_event_from_buf(&mut kitty), Some(InputEvent::Enter));
        assert_eq!(take_event_from_buf(&mut kitty), Some(InputEvent::Esc));
        assert_eq!(take_event_from_buf(&mut kitty), Some(InputEvent::ShiftTab));
        assert_eq!(take_event_from_buf(&mut kitty), Some(InputEvent::CtrlR));
        assert_eq!(take_event_from_buf(&mut kitty), Some(InputEvent::CtrlE));
        assert_eq!(take_event_from_buf(&mut kitty), Some(InputEvent::Backspace));

        let mut mok = b"\x1b[27;5;114~\x1b[27;1;13~\x1b[1;5C".to_vec();
        assert_eq!(take_event_from_buf(&mut mok), Some(InputEvent::CtrlR));
        assert_eq!(take_event_from_buf(&mut mok), Some(InputEvent::Enter));
        assert_eq!(take_event_from_buf(&mut mok), Some(InputEvent::Right));

        // X10 left press at col=10 (32+10=42='*'), row=5 (32+5=37='%'), release (35='#'), wheel up (96='`')
        let mut x10 = b"\x1b[M *\x25\x1b[M#*\x25\x1b[M`*\x25".to_vec();
        assert_eq!(take_event_from_buf(&mut x10), Some(InputEvent::MouseClick { col: 10, row: 5 }));
        assert_eq!(take_event_from_buf(&mut x10), Some(InputEvent::Ignored));
        assert_eq!(take_event_from_buf(&mut x10), Some(InputEvent::ScrollUp));
        assert!(x10.is_empty());
    }
}
