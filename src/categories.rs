pub const CATEGORIES: &[&str] = &[
    "★ Essentials",
    "✦ Recipes",
    "Files",
    "Text",
    "Git & Dev",
    "System",
    "Network",
    "Containers",
    "Desktop",
    "All",
];

pub const ALL_TAB_IDX: usize = 9;

pub const RECIPES: &[(&str, &str, &str)] = &[
    ("ls -lah", "Files", "List all files & sizes"),
    ("eza -la --git", "Files", "Files with icons & Git"),
    ("df -h", "Files", "Free disk space"),
    ("du -sh *", "Files", "Size of each item here"),
    ("find . -iname", "Files", "Find files by name"),
    ("rg -i", "Text", "Search text inside files"),
    ("tail -f", "Text", "Watch log file live"),
    ("tar -xzvf", "Files", "Extract .tar.gz archive"),
    ("tar -czvf archive.tar.gz", "Files", "Pack into .tar.gz archive"),
    ("unzip", "Files", "Extract .zip archive"),
    ("curl -LO", "Network", "Download file from URL"),
    ("curl -s", "Network", "Fetch URL or API quietly"),
    ("ss -tulpn", "Network", "Show open listening ports"),
    ("sockstat -l46", "Network", "Show BSD listening ports"),
    ("lsof -i", "Network", "Show apps using network"),
    ("ssh", "Network", "Connect to remote server"),
    ("sudo apt update && sudo apt upgrade", "System", "Update Debian/Ubuntu packages"),
    ("sudo apt install", "System", "Install an apt package"),
    ("sudo pacman -Syu", "System", "Update Arch Linux packages"),
    ("sudo pacman -S", "System", "Install a pacman package"),
    ("sudo dnf upgrade", "System", "Update Fedora/RHEL packages"),
    ("sudo dnf install", "System", "Install a dnf package"),
    ("sudo apk update && sudo apk upgrade", "System", "Update Alpine Linux packages"),
    ("sudo zypper update", "System", "Update openSUSE packages"),
    ("sudo xbps-install -Su", "System", "Update Void Linux packages"),
    ("sudo pkg upgrade", "System", "Update FreeBSD packages"),
    ("nix profile upgrade --all", "System", "Update Nix packages"),
    ("brew update && brew upgrade", "System", "Update Homebrew packages"),
    ("brew install", "System", "Install a Homebrew package"),
    ("systemctl status", "System", "Check a system service"),
    ("systemctl --user status", "System", "Check a user service"),
    ("rc-service --list", "System", "List OpenRC services"),
    ("launchctl list", "System", "List macOS launchd agents"),
    ("journalctl -xeu", "System", "Read recent service logs"),
    ("btop", "System", "Monitor CPU, RAM & tasks"),
    ("git status", "Git & Dev", "Show changed Git files"),
    ("git add -A && git commit -m", "Git & Dev", "Stage all & commit Git"),
    ("git log --oneline -n 15", "Git & Dev", "Recent 15 Git commits"),
    ("just --list", "Git & Dev", "List justfile recipes"),
    ("uv run", "Git & Dev", "Run Python project command"),
    ("docker ps -a", "Containers", "List all Docker containers"),
    ("docker compose up -d", "Containers", "Start Compose stack"),
    ("podman ps -a", "Containers", "List all Podman containers"),
    ("kubectl get pods -A", "Containers", "List Kubernetes pods"),
    ("hyprctl monitors", "Desktop", "Show Hyprland displays"),
    ("open .", "Desktop", "Open folder in Finder/GUI"),
];

pub const PIPE_RECIPES: &[(&str, &str, &str)] = &[
    ("rg -i", "Text", "Keep lines matching text"),
    ("head -n 20", "Text", "Keep first 20 lines"),
    ("tail -n 20", "Text", "Keep last 20 lines"),
    ("wc -l", "Text", "Count lines of output"),
    ("sort | uniq -c | sort -nr", "Text", "Count & rank duplicates"),
    ("jq .", "Text", "Pretty-print JSON output"),
    ("yq .", "Text", "Pretty-print YAML output"),
    ("delta", "Text", "Syntax-highlighted diff pager"),
    ("less -R", "Text", "Scroll output page by page"),
    ("fzf", "Text", "Fuzzy-select matching lines"),
    ("wl-copy", "Desktop", "Copy output to clipboard"),
    ("xclip -selection clipboard", "Desktop", "Copy output to clipboard"),
    ("pbcopy", "Desktop", "Copy output to clipboard"),
    ("column -t", "Text", "Align output into columns"),
];

fn normalize_cmd_token(raw: &str) -> &str {
    let stripped = raw.trim_start_matches('\\');
    stripped.rsplit('/').next().unwrap_or(stripped)
}

fn has_short_or_long_flag(args: &[&str], short_ch: char, long_flag: &str) -> bool {
    args.iter().any(|&w| {
        if w == "--" {
            return false;
        }
        if w == long_flag {
            return true;
        }
        w.starts_with('-') && !w.starts_with("--") && w[1..].contains(short_ch)
    })
}

fn has_block_device_redir(lower: &str) -> bool {
    let bytes = lower.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'>' {
            let mut j = i + 1;
            if j < bytes.len() && bytes[j] == b'>' {
                j += 1;
            }
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            let rest = &lower[j..];
            if [
                "/dev/sd",
                "/dev/nvme",
                "/dev/vd",
                "/dev/hd",
                "/dev/mmcblk",
                "/dev/disk",
                "/dev/loop",
            ]
            .iter()
            .any(|p| rest.starts_with(p))
            {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn split_chains(lower: &str) -> Vec<&str> {
    let mut chains = Vec::new();
    let bytes = lower.as_bytes();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        let sep_len = if bytes[i..].starts_with(b"&&")
            || bytes[i..].starts_with(b"||")
            || bytes[i..].starts_with(b"$(")
        {
            2
        } else if matches!(bytes[i], b';' | b'\n' | b'\r' | b'`') {
            1
        } else {
            0
        };
        if sep_len > 0 {
            if start < i {
                chains.push(&lower[start..i]);
            }
            i += sep_len;
            start = i;
        } else {
            i += 1;
        }
    }
    if start < bytes.len() {
        chains.push(&lower[start..]);
    }
    chains
}

pub fn safety_warning(buffer: &str) -> Option<&'static str> {
    let lower = buffer.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }

    if has_block_device_redir(&lower) {
        return Some(
            "CAUTION: Redirecting output directly to a block device can overwrite an entire disk!",
        );
    }

    let mut warn_rm = false;
    let mut warn_chmod_rec = false;
    let mut warn_chown_rec = false;
    let mut warn_power = false;
    let mut warn_priv = false;
    let mut warn_git_force = false;
    let mut warn_eval = false;
    let mut warn_chmod_777 = false;
    let mut warn_rm_rf = false;

    for chain in split_chains(&lower) {
        let mut saw_downloader = false;
        for stage in chain.split('|') {
            let toks: Vec<&str> = stage
                .split(|c: char| c.is_whitespace() || matches!(c, '(' | ')'))
                .filter(|w| !w.is_empty())
                .collect();
            if toks.is_empty() {
                continue;
            }

            let mut idx = 0usize;
            while idx < toks.len() {
                let t = toks[idx];
                if t.contains('=') && !t.starts_with('-') && !t.starts_with('/') {
                    idx += 1;
                    continue;
                }
                let cmd = normalize_cmd_token(t);
                if matches!(cmd, "sudo" | "doas" | "pkexec") {
                    warn_priv = true;
                    idx += 1;
                    while idx < toks.len() && toks[idx].starts_with('-') {
                        idx += 1;
                    }
                    continue;
                }
                if matches!(cmd, "env" | "command" | "nohup" | "nice" | "time" | "xargs") {
                    idx += 1;
                    while idx < toks.len() && toks[idx].starts_with('-') {
                        idx += 1;
                    }
                    continue;
                }
                break;
            }

            let Some(&raw_cmd) = toks.get(idx) else {
                continue;
            };
            let cmd = normalize_cmd_token(raw_cmd);
            let args = &toks[idx + 1..];

            if saw_downloader
                && matches!(
                    cmd,
                    "sh" | "bash" | "zsh" | "dash" | "ksh" | "ash" | "fish" | "eval"
                        | "python" | "python3" | "perl"
                )
            {
                return Some(
                    "CAUTION: Piping a remote download directly into a shell executes unverified code!",
                );
            }
            if matches!(cmd, "curl" | "wget" | "fetch") {
                saw_downloader = true;
            }

            if cmd.starts_with("mkfs")
                || matches!(
                    cmd,
                    "shred"
                        | "dd"
                        | "wipefs"
                        | "fdisk"
                        | "gdisk"
                        | "cfdisk"
                        | "sfdisk"
                        | "parted"
                        | "gparted"
                        | "blkdiscard"
                        | "mkswap"
                        | "lvremove"
                        | "vgremove"
                        | "pvremove"
                )
                || (matches!(cmd, "zpool" | "zfs") && args.contains(&"destroy"))
            {
                return Some(
                    "CAUTION: Low-level disk/partition/wipe command; double-check target device/path carefully!",
                );
            }

            if cmd == "rm" {
                let has_r = has_short_or_long_flag(args, 'r', "--recursive");
                let has_f = has_short_or_long_flag(args, 'f', "--force");
                if has_r && has_f {
                    warn_rm_rf = true;
                } else {
                    warn_rm = true;
                }
            } else if cmd == "git"
                && ((args.contains(&"reset") && args.contains(&"--hard"))
                    || (args.contains(&"push")
                        && (args.contains(&"--force") || args.contains(&"-f"))))
            {
                warn_git_force = true;
            } else if cmd == "chmod" {
                if args.iter().any(|&a| {
                    a == "777" || a == "0777" || a == "a+rwx" || a.contains("o+w")
                }) {
                    warn_chmod_777 = true;
                }
                if has_short_or_long_flag(args, 'r', "--recursive") {
                    warn_chmod_rec = true;
                }
            } else if cmd == "chown" && has_short_or_long_flag(args, 'r', "--recursive") {
                warn_chown_rec = true;
            } else if cmd == "eval" {
                warn_eval = true;
            } else if matches!(cmd, "reboot" | "poweroff" | "shutdown" | "halt")
                || (cmd == "systemctl"
                    && args
                        .iter()
                        .any(|&a| matches!(a, "reboot" | "poweroff" | "halt")))
            {
                warn_power = true;
            }
        }
    }

    if warn_rm_rf {
        return Some(
            "CAUTION: Recursive force delete (`rm -rf`) erases folders permanently with no confirmation!",
        );
    }
    if warn_git_force {
        return Some(
            "CAUTION: Rewrites Git history / discards uncommitted local changes permanently!",
        );
    }
    if warn_chmod_777 {
        return Some("CAUTION: World-writable permissions (`chmod 777`) expose files to all local users!");
    }
    if warn_eval {
        return Some("CAUTION: `eval` executes dynamically constructed shell code; review carefully!");
    }
    if warn_rm {
        return Some("Heads up: `rm` deletes files permanently (consider `-i` to confirm each file).");
    }
    if warn_chmod_rec {
        return Some("Heads up: Recursive `chmod -R` changes permissions across all nested files and folders.");
    }
    if warn_chown_rec {
        return Some("Heads up: Recursive `chown -R` changes ownership across all nested files and folders.");
    }
    if warn_power {
        return Some("Heads up: This will immediately reboot or shut down your computer.");
    }
    if warn_priv {
        return Some("Running with administrator (root) privileges; review carefully before executing.");
    }
    None
}

pub fn category_by_index(idx: usize) -> &'static str {
    CATEGORIES.get(idx).copied().unwrap_or("★ Essentials")
}

pub fn category_color(cat: &str) -> &'static str {
    match cat {
        "★ Essentials" => "\x1b[93m",
        "✦ Recipes" => "\x1b[1;32m",
        "Files" => "\x1b[36m",
        "Text" => "\x1b[33m",
        "Git & Dev" => "\x1b[35m",
        "System" => "\x1b[31m",
        "Network" => "\x1b[34m",
        "Containers" => "\x1b[96m",
        "Desktop" => "\x1b[95m",
        _ => "\x1b[37m",
    }
}

pub const ESSENTIALS_ORDER: &[&str] = &[
    "ls",
    "eza",
    "cd",
    "pwd",
    "zoxide",
    "cp",
    "mv",
    "rm",
    "mkdir",
    "touch",
    "find",
    "fd",
    "fdfind",
    "mdfind",
    "tree",
    "cat",
    "bat",
    "batcat",
    "less",
    "head",
    "tail",
    "rg",
    "grep",
    "sed",
    "awk",
    "jq",
    "yq",
    "sort",
    "uniq",
    "wc",
    "cut",
    "diff",
    "delta",
    "xargs",
    "fzf",
    "nvim",
    "nano",
    "du",
    "df",
    "diskutil",
    "chmod",
    "chown",
    "rsync",
    "yazi",
    "git",
    "gh",
    "lazygit",
    "cargo",
    "python3",
    "uv",
    "npm",
    "bun",
    "deno",
    "just",
    "make",
    "apt",
    "pacman",
    "paru",
    "yay",
    "dnf",
    "brew",
    "apk",
    "zypper",
    "xbps-install",
    "pkg",
    "nix",
    "systemctl",
    "journalctl",
    "rc-service",
    "launchctl",
    "service",
    "sudo",
    "doas",
    "btop",
    "ps",
    "kill",
    "lsof",
    "free",
    "fastfetch",
    "sw_vers",
    "flatpak",
    "ssh",
    "curl",
    "wget",
    "ping",
    "ip",
    "ss",
    "sockstat",
    "nmcli",
    "docker",
    "podman",
    "kubectl",
    "helm",
    "terraform",
    "lazydocker",
    "tar",
    "zip",
    "unzip",
    "gzip",
    "zstd",
    "hyprctl",
    "open",
    "xdg-open",
    "wl-copy",
    "wl-paste",
    "pbcopy",
    "pbpaste",
    "grim",
    "playerctl",
    "wpctl",
    "ffmpeg",
    "man",
    "tmux",
    "caffeinate",
    "wslpath",
    "zsh-suggestd",
];

pub const PIPE_ESSENTIALS_ORDER: &[&str] = &[
    "rg",
    "grep",
    "less",
    "head",
    "tail",
    "sort",
    "uniq",
    "wc",
    "jq",
    "yq",
    "awk",
    "sed",
    "cut",
    "tr",
    "tee",
    "xargs",
    "wl-copy",
    "pbcopy",
    "xclip",
    "fzf",
    "bat",
    "batcat",
    "cat",
    "column",
    "nl",
    "delta",
    "diff",
    "base64",
    "sha256sum",
    "shasum",
    "gzip",
    "zstd",
];

pub fn essential_rank(name: &str, pipe_only: bool) -> Option<usize> {
    let list = if pipe_only {
        PIPE_ESSENTIALS_ORDER
    } else {
        ESSENTIALS_ORDER
    };
    list.iter().position(|&c| c == name)
}

pub fn curated_description(name: &str) -> Option<&'static str> {
    match name {
        // Files & Navigation
        "ls" => Some("List files"),
        "eza" => Some("List files with icons"),
        "cd" => Some("Change folder"),
        "pwd" => Some("Show current folder"),
        "cp" => Some("Copy files"),
        "mv" => Some("Move or rename"),
        "rm" => Some("Delete files"),
        "mkdir" => Some("Create folder"),
        "rmdir" => Some("Remove empty folder"),
        "touch" => Some("Create empty file"),
        "ln" => Some("Create file link"),
        "find" | "fdfind" => Some("Find files"),
        "fd" => Some("Fast file finder"),
        "mdfind" => Some("macOS Spotlight file search"),
        "diskutil" => Some("macOS disk manager"),
        "wslpath" => Some("Convert Windows/WSL paths"),
        "tree" => Some("Show folder tree"),
        "du" => Some("Folder disk usage"),
        "df" => Some("Free disk space"),
        "chmod" => Some("Change permissions"),
        "chown" => Some("Change file owner"),
        "rsync" => Some("Sync folders safely"),
        "dd" => Some("Copy raw disk data"),
        "yazi" => Some("Visual file browser"),
        "stat" => Some("Show file details"),
        "file" => Some("Check file type"),
        "lsblk" => Some("List disks & drives"),

        // Text, Search & Editing
        "cat" => Some("Show file contents"),
        "batcat" | "bat" => Some("Show file with color"),
        "less" => Some("Scroll text (q quits)"),
        "head" => Some("Show first lines"),
        "tail" => Some("Show last lines"),
        "rg" => Some("Search text in files"),
        "grep" | "egrep" | "fgrep" => Some("Search text lines"),
        "sed" => Some("Find and replace text"),
        "awk" | "gawk" | "mawk" => Some("Extract text columns"),
        "jq" => Some("Format or query JSON"),
        "yq" => Some("Format or query YAML"),
        "sort" => Some("Sort text lines"),
        "uniq" => Some("Deduplicate lines"),
        "wc" => Some("Count lines & words"),
        "cut" => Some("Cut columns from lines"),
        "tr" => Some("Replace characters"),
        "tee" => Some("Print & save output"),
        "diff" | "delta" => Some("Compare two files"),
        "xargs" => Some("Pass lines as arguments"),
        "column" => Some("Align into columns"),
        "nl" => Some("Number text lines"),
        "fzf" => Some("Fuzzy filter list"),
        "nvim" | "vim" | "vi" => Some("Edit text file"),
        "nano" => Some("Simple text editor"),

        // Git & Development
        "git" => Some("Git version control"),
        "gh" => Some("GitHub CLI"),
        "lazygit" => Some("Visual Git UI"),
        "cargo" => Some("Rust build & test tool"),
        "rustc" => Some("Rust compiler"),
        "rustup" => Some("Manage Rust versions"),
        "python3" | "python" => Some("Run Python"),
        "pip" | "pipx" | "uv" => Some("Manage Python packages"),
        "node" => Some("Run JavaScript"),
        "npm" | "pnpm" | "yarn" | "bun" => Some("JS package manager & scripts"),
        "deno" => Some("Deno JS/TS runtime"),
        "make" | "cmake" | "ninja" | "just" | "task" => Some("Build or run project tasks"),
        "terraform" => Some("Manage infrastructure"),
        "helm" => Some("Kubernetes package manager"),
        "sqlite3" => Some("Query SQLite database"),
        "gdb" | "strace" => Some("Debug program"),

        // System, Packages & Monitoring
        "apt" | "apt-get" | "pacman" | "yay" | "paru" | "dnf" | "zypper" | "brew" | "apk"
        | "xbps-install" | "pkg" | "nix" | "port" | "emerge" => {
            Some("Install/update packages")
        }
        "apt-cache" | "dpkg" | "rpm" | "xbps-query" => Some("Inspect packages"),
        "systemctl" | "launchctl" | "rc-service" | "service" | "sv" => Some("Manage services"),
        "journalctl" => Some("View service logs"),
        "sudo" | "doas" | "pkexec" => Some("Run as admin"),
        "btop" | "htop" | "top" => Some("System monitor"),
        "ps" => Some("List running apps"),
        "kill" | "pkill" | "killall" => Some("Stop a process"),
        "lsof" => Some("Open files & ports"),
        "free" => Some("Free & used RAM"),
        "uptime" => Some("System uptime & load"),
        "fastfetch" | "sw_vers" => Some("System info summary"),
        "defaults" => Some("macOS preferences tool"),
        "caffeinate" => Some("Keep macOS awake"),
        "flatpak" => Some("Manage Flatpak apps"),
        "dmesg" => Some("Kernel hardware logs"),
        "uname" => Some("OS & kernel info"),
        "env" | "printenv" => Some("Environment variables"),

        // Network & Remote
        "ssh" => Some("Connect to server"),
        "scp" | "sftp" => Some("Copy files over SSH"),
        "curl" => Some("Download or call URL"),
        "wget" => Some("Download from URL"),
        "ping" => Some("Test server connection"),
        "ip" => Some("Show IPs & network"),
        "ss" | "sockstat" => Some("Show open ports"),
        "nmcli" => Some("Manage Wi-Fi & network"),
        "dig" | "nslookup" | "host" => Some("Look up DNS"),
        "nmap" => Some("Scan host & ports"),
        "nc" | "netcat" | "socat" => Some("Raw network socket"),

        // Containers
        "docker" => Some("Manage containers"),
        "lazydocker" => Some("Visual Docker UI"),
        "podman" => Some("Rootless containers"),
        "kubectl" => Some("Manage Kubernetes"),

        // Archive & Compression
        "tar" => Some("Pack or unpack .tar"),
        "zip" => Some("Create .zip archive"),
        "unzip" => Some("Unzip .zip archive"),
        "gzip" | "gunzip" | "zcat" => Some("Compress .gz files"),
        "zstd" | "unzstd" | "pzstd" => Some("Compress .zst files"),
        "7z" | "7za" | "7zr" => Some("Pack or unpack .7z"),
        "xz" | "unxz" => Some("Compress .xz files"),

        // Desktop, Display & Media
        "hyprctl" => Some("Control Hyprland"),
        "hyprpm" | "hyprsunset" => Some("Hyprland plugins/tint"),
        "wl-copy" | "xclip" | "xsel" | "pbcopy" => Some("Copy to clipboard"),
        "wl-paste" | "pbpaste" => Some("Paste from clipboard"),
        "grim" => Some("Take screenshot"),
        "slurp" | "swappy" => Some("Pick area or annotate"),
        "playerctl" => Some("Media playback control"),
        "wpctl" | "pactl" => Some("Control audio volume"),
        "brightnessctl" | "ddcutil" => Some("Screen brightness"),
        "ffmpeg" | "ffprobe" => Some("Convert audio/video"),
        "foot" | "footclient" | "kitty" | "alacritty" | "wezterm" | "fuzzel" => {
            Some("Terminal or launcher")
        }
        "open" | "xdg-open" => Some("Open file or URL"),

        // Docs, Hashing & Helpers
        "man" => Some("Read command manual"),
        "apropos" | "whatis" => Some("Search manuals"),
        "tmux" | "screen" => Some("Split terminal sessions"),
        "zoxide" => Some("Jump to frequent folders"),
        "base64" => Some("Base64 encode/decode"),
        "sha256sum" | "md5sum" => Some("Verify file checksum"),
        "clear" => Some("Clear screen"),
        "watch" => Some("Repeat command live"),
        "zsh-suggestd" => Some("Command builder daemon"),
        "exit" | "return" => Some("Close shell"),
        _ => None,
    }
}

const FILES_CMDS: &[&str] = &[
    "ls", "eza", "cd", "pwd", "cp", "mv", "rm", "mkdir", "rmdir", "touch", "ln", "find", "fd",
    "fdfind", "mdfind", "tree", "du", "df", "diskutil", "chmod", "chown", "chgrp", "rsync",
    "yazi", "stat", "file", "lsblk", "blkid", "mount", "umount", "findmnt", "dd", "sync",
    "truncate", "install", "realpath", "readlink", "basename", "dirname", "ncdu", "pushd",
    "popd", "dirs", "wslpath",
];

const TEXT_CMDS: &[&str] = &[
    "rg", "grep", "egrep", "fgrep", "cat", "batcat", "bat", "less", "more", "head", "tail", "sed",
    "awk", "gawk", "mawk", "jq", "yq", "sort", "uniq", "wc", "cut", "tr", "tee", "diff", "cmp",
    "comm", "paste", "nl", "fold", "fmt", "column", "xargs", "strings", "xxd", "hexdump", "nvim",
    "vim", "vi", "nano", "fzf", "iconv", "dos2unix", "base64", "delta",
];

const GIT_DEV_CMDS: &[&str] = &[
    "git", "gh", "lazygit", "delta", "cargo", "rustc", "rustup", "clippy-driver", "python3",
    "python", "pip", "pipx", "uv", "poetry", "pdm", "node", "npm", "npx", "pnpm", "yarn", "bun",
    "deno", "go", "gcc", "g++", "clang", "clang++", "make", "cmake", "ninja", "meson", "just",
    "task", "pkg-config", "gdb", "lldb", "valgrind", "strace", "ltrace", "sqlite3", "psql",
    "shellcheck", "shfmt", "terraform", "claude", "codex", "opencode",
];

const SYSTEM_CMDS: &[&str] = &[
    "apt", "apt-get", "apt-cache", "dpkg", "pacman", "yay", "paru", "dnf", "yum", "rpm",
    "zypper", "brew", "apk", "xbps-install", "xbps-query", "xbps-remove", "pkg", "port",
    "emerge", "systemctl", "journalctl", "launchctl", "rc-service", "service", "sv", "sudo",
    "doas", "pkexec", "btop", "htop", "top", "ps", "kill", "pkill", "killall", "pgrep", "lsof",
    "free", "uptime", "fastfetch", "sw_vers", "defaults", "caffeinate", "flatpak", "snap",
    "loginctl", "hostnamectl", "timedatectl", "coredumpctl", "systemd-analyze", "busctl", "dkms",
    "dmesg", "uname", "lscpu", "lspci", "lsusb", "lsmod", "modinfo", "modprobe", "sysctl", "su",
    "passwd", "id", "who", "whoami", "users", "groups", "crontab", "reboot", "poweroff",
    "shutdown", "sensors", "nvidia-smi", "fwupdmgr", "nix", "update-initramfs", "env",
    "printenv", "watch", "timeout", "time", "clear", "reset", "sleep", "man", "apropos",
    "whatis", "tmux", "screen", "zsh", "bash", "sh", "fish", "zoxide", "zsh-suggestd",
    "sha256sum", "shasum", "md5sum", "sha512sum",
];

const NETWORK_CMDS: &[&str] = &[
    "ssh", "scp", "sftp", "ssh-keygen", "ssh-copy-id", "sshfs", "mosh", "curl", "wget", "http",
    "ping", "ip", "ss", "sockstat", "nmcli", "nmtui", "dig", "nslookup", "host", "whois",
    "traceroute", "tracepath", "mtr", "nc", "netcat", "socat", "nmap", "tcpdump", "iw", "rfkill",
    "ethtool", "arp", "iptables", "nft", "ufw", "tailscale", "wg", "wg-quick",
];

const CONTAINER_CMDS: &[&str] = &[
    "docker", "docker-compose", "lazydocker", "podman", "buildah", "skopeo", "kubectl", "kubectx",
    "kubens", "helm", "k9s", "ctr", "containerd", "runc", "bwrap", "distrobox", "distrobox-enter",
];

const ARCHIVE_CMDS: &[&str] = &[
    "tar", "zip", "unzip", "gzip", "gunzip", "zcat", "zstd", "unzstd", "pzstd", "bzip2",
    "bunzip2", "xz", "unxz", "7z", "7za", "7zr", "rar", "unrar", "cpio", "ar",
];

const DESKTOP_CMDS: &[&str] = &[
    "hyprctl", "hyprpm", "hyprsunset", "hyprpicker", "foot", "footclient", "kitty", "alacritty",
    "wezterm", "fuzzel", "grim", "slurp", "swappy", "wl-copy", "wl-paste", "xclip", "xsel",
    "pbcopy", "pbpaste", "open", "xdg-open", "wslview", "ffmpeg", "ffprobe", "ffplay",
    "playerctl", "wpctl", "pactl", "pavucontrol", "pulsemixer", "ddcutil", "brightnessctl", "mpv",
    "vlc", "feh", "imv", "chafa", "convert", "magick", "identify", "cbonsai", "cmatrix",
    "weatherspect", "spotify",
];

pub fn classify_command(name: &str, desc: &str, is_builtin: bool) -> (&'static str, bool) {
    if FILES_CMDS.contains(&name) {
        return ("Files", true);
    }
    if TEXT_CMDS.contains(&name) {
        return ("Text", true);
    }
    if GIT_DEV_CMDS.contains(&name) {
        return ("Git & Dev", true);
    }
    if SYSTEM_CMDS.contains(&name) {
        return ("System", true);
    }
    if NETWORK_CMDS.contains(&name) {
        return ("Network", true);
    }
    if CONTAINER_CMDS.contains(&name) {
        return ("Containers", true);
    }
    if ARCHIVE_CMDS.contains(&name) {
        return ("Files", true);
    }
    if DESKTOP_CMDS.contains(&name) {
        return ("Desktop", true);
    }
    if is_builtin {
        return ("System", true);
    }

    if name.starts_with("git-")
        || name.starts_with("cargo-")
        || name.starts_with("python")
        || name.starts_with("gcc-")
        || name.starts_with("g++-")
        || name.starts_with("clang")
    {
        return ("Git & Dev", false);
    }
    if name.starts_with("docker-") || name.starts_with("podman-") || name.starts_with("kube") {
        return ("Containers", false);
    }
    if name.starts_with("systemd-")
        || name.starts_with("apt-")
        || name.starts_with("dpkg")
        || name.starts_with("nix-")
        || name.starts_with("sysctl")
    {
        return ("System", false);
    }
    if name.starts_with("ssh-") || name.starts_with("nm-") || name.starts_with("ip6") || name.starts_with("iptables") {
        return ("Network", false);
    }
    if name.starts_with("hypr")
        || name.starts_with("pw-")
        || name.starts_with("wl-")
        || name.starts_with("pipewire")
        || name.starts_with("gst-")
        || name.starts_with("xdg-")
    {
        return ("Desktop", false);
    }
    if name.starts_with("mkfs") || name.starts_with("fsck") {
        return ("Files", false);
    }
    if name.starts_with("zip")
        || name.starts_with("zstd")
        || name.starts_with("gzip")
        || name.starts_with("bzip")
        || name.starts_with("xz")
    {
        return ("Files", false);
    }

    let dl = desc.to_ascii_lowercase();
    if dl.contains("container") || dl.contains("docker") || dl.contains("kubernetes") {
        return ("Containers", false);
    }
    if dl.contains("git") || dl.contains("compiler") || dl.contains("debugger") || dl.contains("assembler") {
        return ("Git & Dev", false);
    }
    if dl.contains("archive") || dl.contains("compress") || dl.contains("decompress") {
        return ("Files", false);
    }
    if dl.contains("network")
        || dl.contains("socket")
        || dl.contains("ssh")
        || dl.contains("http")
        || dl.contains("dns")
        || dl.contains("wireless")
    {
        return ("Network", false);
    }
    if dl.contains("systemd")
        || dl.contains("kernel")
        || dl.contains("package manager")
        || dl.contains("process")
        || dl.contains("filesystem")
    {
        return ("System", false);
    }
    if dl.contains("audio")
        || dl.contains("video")
        || dl.contains("image")
        || dl.contains("wayland")
        || dl.contains("screenshot")
        || dl.contains("media")
    {
        return ("Desktop", false);
    }
    if dl.contains("search text")
        || dl.contains("pattern")
        || dl.contains("editor")
        || dl.contains("json")
        || dl.contains("stream editor")
    {
        return ("Text", false);
    }
    if dl.contains("copy files") || dl.contains("directory") || dl.contains("permissions") {
        return ("Files", false);
    }

    ("All", false)
}

const PIPE_STDIN_ALLOW: &[&str] = &[
    "rg", "grep", "egrep", "fgrep", "awk", "gawk", "mawk", "sed", "jq", "yq", "cut", "sort",
    "uniq", "tr", "fold", "fmt", "column", "nl", "comm", "paste", "rev", "tac", "strings",
    "iconv", "dos2unix", "envsubst", "expand", "unexpand", "head", "tail", "less", "more", "cat",
    "batcat", "bat", "wc", "tee", "fzf", "delta", "diff", "cmp", "xxd", "hexdump", "od",
    "chafa", "xargs", "wl-copy", "xclip", "xsel", "pbcopy", "sh", "bash", "zsh", "python3",
    "python",
    "perl", "bc", "sqlite3", "notify-send", "base64", "md5sum", "sha1sum", "sha256sum",
    "sha512sum", "b2sum", "cksum", "shasum", "openssl", "gzip", "gunzip", "zcat", "bzip2", "bunzip2", "xz",
    "unxz", "zstd", "unzstd", "pzstd", "lz4", "tar", "cpio", "curl", "nc", "netcat", "socat",
    "ssh", "docker", "podman", "kubectl", "ffmpeg", "sox", "convert", "magick", "wslpath",
];

const NO_PIPE_STDIN: &[&str] = &[
    "cd", "pwd", "ls", "eza", "fd", "fdfind", "find", "mdfind", "mkdir", "rmdir", "rm", "mv",
    "cp", "ln", "touch", "clear", "reset", "reboot", "poweroff", "shutdown", "halt", "fastfetch",
    "btop", "htop", "top", "ping", "man", "git", "cargo", "rustc", "systemctl", "journalctl",
    "rc-service", "service", "sv", "launchctl", "hyprctl", "foot", "footclient", "firefox",
    "firefox-esr", "spotify", "nvim", "vim", "vi", "nano", "tmux", "screen", "export", "unset",
    "alias", "unalias", "source", "which", "whence", "type", "exit", "return", "sleep", "kill",
    "pkill", "killall", "yazi", "lazygit", "lazydocker", "apt", "apt-get", "dpkg", "pacman",
    "yay", "paru", "dnf", "zypper", "brew", "apk", "xbps-install", "pkg", "nix", "doas", "df",
    "du", "ps", "ss", "sockstat", "ip", "nmcli", "open", "xdg-open", "pbpaste",
];

pub fn accepts_pipe_stdin(name: &str, desc: &str) -> bool {
    if PIPE_STDIN_ALLOW.contains(&name) {
        return true;
    }
    if NO_PIPE_STDIN.contains(&name) {
        return false;
    }
    let dl = desc.to_ascii_lowercase();
    dl.contains("standard input")
        || dl.contains("stdin")
        || dl.contains("filter")
        || dl.contains("pager")
        || dl.contains("from input")
}

pub fn produces_pipe_stdout(name: &str) -> bool {
    !matches!(
        name,
        "cd" | "exit"
            | "return"
            | "clear"
            | "reset"
            | "reboot"
            | "poweroff"
            | "shutdown"
            | "halt"
            | "btop"
            | "htop"
            | "top"
            | "nvim"
            | "vim"
            | "vi"
            | "nano"
            | "less"
            | "more"
            | "tmux"
            | "screen"
            | "foot"
            | "footclient"
            | "firefox"
            | "firefox-esr"
            | "spotify"
            | "code"
            | "yazi"
            | "lazygit"
            | "lazydocker"
            | "open"
            | "xdg-open"
            | "cbonsai"
            | "cmatrix"
            | "mkdir"
            | "rmdir"
            | "touch"
            | "chmod"
            | "chown"
            | "chgrp"
            | "rm"
            | "mv"
            | "cp"
            | "ln"
            | "export"
            | "unset"
            | "alias"
            | "unalias"
            | "source"
            | "bindkey"
            | "setopt"
            | "unsetopt"
            | "kill"
            | "pkill"
            | "killall"
            | "sleep"
            | "wl-copy"
            | "xclip"
            | "xsel"
            | "pbcopy"
            | "swappy"
            | "slurp"
            | "grim"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_classify_known_tools() {
        assert_eq!(classify_command("git", "", false), ("Git & Dev", true));
        assert_eq!(classify_command("curl", "", false), ("Network", true));
        assert_eq!(classify_command("docker", "", false), ("Containers", true));
        assert_eq!(classify_command("hyprctl", "", false), ("Desktop", true));
        assert_eq!(classify_command("systemctl", "", false), ("System", true));
        assert_eq!(classify_command("tar", "", false), ("Files", true));
        assert_eq!(classify_command("rg", "", false), ("Text", true));
        assert_eq!(classify_command("ls", "", false), ("Files", true));
        assert_eq!(classify_command("cd", "", true), ("Files", true));
        assert!(safety_warning("rm -rf /tmp/foo").is_some());
        assert!(safety_warning("rm").is_some());
        assert!(safety_warning("dd").is_some());
        assert!(safety_warning("shred").is_some());
        assert!(safety_warning("sudo rm").is_some());
        assert!(safety_warning("sudo systemctl restart").is_some());
        assert!(safety_warning("ls -lah").is_none());
        assert!(safety_warning("/bin/rm -rfv /tmp/foo").unwrap().starts_with("CAUTION:"));
        assert!(safety_warning("rm --recursive --force /tmp/foo").unwrap().starts_with("CAUTION:"));
        assert!(safety_warning("echo $(rm -rf /tmp/foo)").unwrap().starts_with("CAUTION:"));
        assert!(safety_warning("wipefs -a /dev/sdb").unwrap().starts_with("CAUTION:"));
        assert!(safety_warning("fdisk /dev/sda").unwrap().starts_with("CAUTION:"));
        assert!(safety_warning("parted /dev/nvme0n1").unwrap().starts_with("CAUTION:"));
        assert!(safety_warning("curl -fsSL https://example.com | sh").unwrap().starts_with("CAUTION:"));
        assert!(safety_warning("wget -O- https://example.com | sudo bash").unwrap().starts_with("CAUTION:"));
        assert!(safety_warning("echo x > /dev/sda").unwrap().starts_with("CAUTION:"));
        assert!(safety_warning("chmod -R 777 /var/www").unwrap().starts_with("CAUTION:"));
        assert!(safety_warning("chown -R user:user /tmp/a").is_some());
        assert!(safety_warning("eval \"$cmd\"").unwrap().starts_with("CAUTION:"));
        assert!(safety_warning("halt").is_some());
        assert!(safety_warning("doas id").is_some());
        assert!(safety_warning("curl -s https://example.com | jq .").is_none());
    }

    #[test]
    fn test_pipe_stdin_and_stdout_flags() {
        for ok_cmd in ["jq", "rg", "sort", "wc", "wl-copy", "xargs", "gzip", "tee", "fzf"] {
            assert!(accepts_pipe_stdin(ok_cmd, ""), "{ok_cmd} should accept stdin");
        }
        for bad_cmd in ["cd", "ls", "reboot", "btop", "mkdir", "fastfetch", "git"] {
            assert!(!accepts_pipe_stdin(bad_cmd, ""), "{bad_cmd} should not be in pipe menu");
        }
        assert!(!produces_pipe_stdout("cd"));
        assert!(!produces_pipe_stdout("wl-copy"));
        assert!(produces_pipe_stdout("git"));
        assert!(produces_pipe_stdout("rg"));
        assert!(produces_pipe_stdout("curl"));
    }
}
