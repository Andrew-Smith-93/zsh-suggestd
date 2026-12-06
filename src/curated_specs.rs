use crate::model::FlagSpec;

fn match_list(list: &[&str], short: Option<&str>, long: Option<&str>) -> Option<usize> {
    list.iter().position(|&item| short == Some(item) || long == Some(item))
}

pub fn curated_flag_rank(
    cmd: &str,
    subcmd: Option<&str>,
    short: Option<&str>,
    long: Option<&str>,
) -> Option<usize> {
    let list: &[&str] = match (cmd, subcmd) {
        ("ls", _) => &["-l", "-a", "-h", "-t", "-r", "-R", "-S", "-1"],
        ("eza", _) => &["-l", "-a", "--tree", "--git", "--icons", "-L", "-s", "-r"],
        ("cp", _) => &["-r", "-i", "-v", "-p", "-u", "-a", "-n"],
        ("mv", _) => &["-i", "-v", "-n", "-u", "-f"],
        ("rm", _) => &["-i", "-r", "-v", "-d", "-f"],
        ("mkdir", _) => &["-p", "-v", "-m"],
        ("find", _) => &[
            "-name",
            "-iname",
            "-type",
            "-maxdepth",
            "-size",
            "-mtime",
            "-empty",
            "-delete",
        ],
        ("fd", _) => &["-H", "-I", "-t", "-e", "-d", "-i", "-a"],
        ("rg", _) => &["-i", "-n", "-l", "-F", "-C", "-g", "-t", "--hidden", "-c", "-v", "-w"],
        ("grep", _) | ("egrep", _) | ("fgrep", _) => {
            &["-i", "-r", "-n", "-v", "-l", "-c", "-E", "-F", "-C", "-w"]
        }
        ("cat", _) => &["-n", "-b", "-A", "-s"],
        ("tar", _) => &["-x", "-c", "-v", "-z", "-f", "-t", "-J", "-C"],
        ("zip", _) => &["-r", "-q", "-u", "-e", "-9"],
        ("unzip", _) => &["-l", "-d", "-q", "-o", "-n"],
        ("curl", _) => &["-L", "-o", "-O", "-s", "-i", "-I", "-X", "-H", "-d", "-f", "-v", "-u"],
        ("ssh", _) => &["-i", "-p", "-L", "-D", "-J", "-v", "-N", "-f", "-o", "-A"],
        ("rsync", _) => &["-a", "-v", "-h", "-z", "--progress", "--dry-run", "--delete", "-e"],
        ("apt", _) | ("apt-get", _) => &["-y", "--dry-run", "--no-install-recommends", "-q"],
        ("systemctl", _) => &["--user", "--now", "--no-pager", "-l", "-n"],
        ("journalctl", _) => &["-u", "--user", "-f", "-n", "-e", "-x", "--since", "-p"],
        ("docker", Some("run")) => &["-d", "-it", "-i", "-t", "-p", "-v", "-e", "--name", "--rm", "--network"],
        ("docker", Some("compose")) | ("docker", Some("compose up")) => &["-d", "--build", "-f", "--profile", "-p", "--wait", "--force-recreate"],
        ("docker", Some("compose logs")) => &["-f", "--tail", "-t", "--since"],
        ("docker", _) => &["-H", "--context", "-D", "-l"],
        ("podman", Some("run")) => &["-d", "-it", "-i", "-t", "-p", "-v", "-e", "--name", "--rm", "--network"],
        ("podman", Some("compose")) | ("podman", Some("compose up")) => &["-d", "--build", "-f", "-p"],
        ("podman", _) => &["--remote", "--connection", "-l"],
        ("kubectl", Some("get")) => &["-n", "-A", "-o", "-w", "-l", "--show-labels"],
        ("kubectl", Some("logs")) => &["-f", "-n", "-c", "--tail", "--previous", "--since"],
        ("kubectl", Some("apply")) => &["-f", "-k", "-n", "--dry-run"],
        ("kubectl", _) => &["-n", "-A", "--context", "-o", "-f"],
        ("brew", _) => &["--cask", "--formula", "--verbose", "--dry-run", "-q"],
        ("pacman", _) => &["-S", "-Syu", "-Ss", "-Si", "-R", "-Rns", "-Q", "-Qs", "-U", "--noconfirm"],
        ("dnf", _) => &["-y", "-q", "-v", "--refresh", "--enablerepo", "--disablerepo"],
        ("just", _) => &["-l", "-f", "-d", "-n", "-u", "--choose", "--evaluate"],
        ("uv", Some("run")) => &["--with", "--python", "-p", "--no-project", "--isolated"],
        ("uv", _) => &["-q", "-v", "--python", "--offline", "--no-cache"],
        ("bun", _) => &["--watch", "--hot", "-d", "-D", "--production"],
        ("npm", _) => &["-D", "--save-dev", "-g", "--global", "-w", "--workspace", "--silent"],
        ("gh", Some("pr")) => &["-w", "--web", "-t", "--title", "-b", "--body", "-B", "--base", "-s", "--state"],
        ("gh", Some("issue")) => &["-w", "--web", "-t", "--title", "-b", "--body", "-l", "--label", "-s", "--state"],
        ("git", Some("commit")) => &["-m", "-a", "--amend", "-v", "-p", "-s", "--no-verify", "-e"],
        ("git", Some("log")) => &["--oneline", "-n", "--graph", "--stat", "-p", "--all"],
        ("git", Some("push")) => &["-u", "--tags", "--force-with-lease", "--dry-run"],
        ("git", Some("diff")) => &["--staged", "--cached", "--stat", "--name-only", "-w"],
        ("git", Some("branch")) => &["-a", "-d", "-D", "-m", "-r"],
        ("git", Some("add")) => &["-A", "-p", "-u", "-n"],
        ("ss", _) => &["-t", "-u", "-l", "-p", "-n", "-a"],
        ("df", _) | ("du", _) => &["-h", "-s", "-T", "-d", "-a"],
        ("hyprctl", _) => &["-j", "-r", "--batch", "--quiet"],
        _ => return None,
    };
    match_list(list, short, long)
}

pub fn curated_subcmd_rank(cmd: &str, name: &str) -> Option<usize> {
    let list: &[&str] = match cmd {
        "git" => &[
            "status", "add", "commit", "push", "pull", "switch", "checkout", "branch", "diff",
            "log", "clone", "stash", "merge", "rebase", "reset", "fetch", "restore", "tag", "init",
        ],
        "systemctl" => &[
            "status",
            "restart",
            "start",
            "stop",
            "enable",
            "disable",
            "reload",
            "is-active",
            "list-units",
            "daemon-reload",
            "cat",
            "list-unit-files",
            "mask",
            "unmask",
        ],
        "docker" | "podman" => &[
            "ps", "run", "exec", "logs", "compose", "build", "images", "stop", "start", "restart",
            "rm", "rmi", "pull", "push", "network", "volume", "system",
        ],
        "docker compose" | "podman compose" => &[
            "up", "down", "logs", "ps", "exec", "build", "pull", "restart", "stop", "start", "config",
        ],
        "kubectl" => &[
            "get", "describe", "logs", "apply", "delete", "exec", "port-forward", "config", "rollout",
            "ctx", "ns", "top", "create", "edit",
        ],
        "brew" => &[
            "install", "uninstall", "upgrade", "update", "search", "info", "list", "services",
            "cleanup", "doctor", "tap", "outdated",
        ],
        "dnf" => &[
            "install", "remove", "upgrade", "update", "search", "info", "list", "provides", "autoremove",
            "clean", "repolist",
        ],
        "uv" => &[
            "run", "sync", "add", "remove", "pip", "venv", "python", "tool", "init", "lock", "build",
        ],
        "bun" => &[
            "run", "install", "add", "remove", "test", "dev", "build", "x", "upgrade", "init",
        ],
        "npm" => &[
            "install", "run", "test", "start", "build", "uninstall", "update", "exec", "init", "audit",
        ],
        "apt" | "apt-get" => &[
            "update",
            "upgrade",
            "install",
            "search",
            "remove",
            "autoremove",
            "show",
            "list",
            "full-upgrade",
        ],
        "hyprctl" => &[
            "monitors",
            "clients",
            "activewindow",
            "workspaces",
            "dispatch",
            "reload",
            "binds",
            "devices",
            "keyword",
            "getoption",
            "configerrors",
            "layers",
            "version",
        ],
        "cargo" => &[
            "run", "build", "test", "check", "clippy", "fmt", "add", "clean", "doc", "update",
            "install", "init",
        ],
        "gh" => &["repo", "pr", "issue", "auth", "gist", "release", "workflow", "run", "status"],
        "gh pr" => &["list", "view", "checkout", "create", "merge", "status", "diff", "checks"],
        "gh issue" => &["list", "view", "create", "close", "reopen", "status", "comment"],
        _ => return None,
    };
    list.iter().position(|&s| s == name)
}

fn cflag(
    short: Option<&str>,
    long: Option<&str>,
    hint: Option<&str>,
    values: &[&str],
    desc: &str,
) -> FlagSpec {
    FlagSpec {
        short: short.map(|s| s.to_string()),
        long: long.map(|s| s.to_string()),
        arg_hint: hint.map(|s| s.to_string()),
        values: values.iter().map(|s| s.to_string()).collect(),
        desc: desc.to_string(),
        source: "curated".to_string(),
    }
}

pub fn supplement_flags(cmd: &str, subcmd: Option<&str>) -> Vec<FlagSpec> {
    if subcmd.is_some() {
        return Vec::new();
    }
    match cmd {
        "ls" => vec![
            cflag(Some("-l"), None, None, &[], "Detailed list"),
            cflag(Some("-a"), Some("--all"), None, &[], "Show hidden files"),
            cflag(Some("-h"), Some("--human-readable"), None, &[], "Readable sizes (K, M, G)"),
            cflag(Some("-t"), None, None, &[], "Newest modified first"),
            cflag(Some("-r"), Some("--reverse"), None, &[], "Reverse order"),
            cflag(Some("-R"), Some("--recursive"), None, &[], "Include subfolders"),
            cflag(Some("-S"), None, None, &[], "Largest files first"),
            cflag(Some("-1"), None, None, &[], "One file per line"),
        ],
        "cp" => vec![
            cflag(Some("-r"), Some("--recursive"), None, &[], "Copy folders recursively"),
            cflag(Some("-i"), Some("--interactive"), None, &[], "Ask before overwrite"),
            cflag(Some("-v"), Some("--verbose"), None, &[], "Show each copied file"),
            cflag(Some("-p"), None, None, &[], "Keep timestamps & perms"),
            cflag(Some("-a"), Some("--archive"), None, &[], "Copy preserving everything"),
        ],
        "mv" => vec![
            cflag(Some("-i"), Some("--interactive"), None, &[], "Ask before overwrite"),
            cflag(Some("-v"), Some("--verbose"), None, &[], "Show each moved file"),
            cflag(Some("-n"), Some("--no-clobber"), None, &[], "Never overwrite files"),
        ],
        "rm" => vec![
            cflag(Some("-i"), None, None, &[], "Ask before each delete"),
            cflag(Some("-r"), Some("--recursive"), None, &[], "Delete folders too"),
            cflag(Some("-v"), Some("--verbose"), None, &[], "Show deleted items"),
            cflag(Some("-f"), Some("--force"), None, &[], "Force without asking"),
        ],
        "find" => vec![
            cflag(Some("-name"), None, Some("<pattern>"), &[], "Match exact filename"),
            cflag(Some("-iname"), None, Some("<pattern>"), &[], "Match name (any case)"),
            cflag(Some("-type"), None, Some("<type>"), &["f", "d", "l"], "Files (f) or folders (d)"),
            cflag(Some("-maxdepth"), None, Some("<N>"), &[], "Max folder depth"),
            cflag(Some("-size"), None, Some("<size>"), &[], "File size (e.g. +10M)"),
            cflag(Some("-mtime"), None, Some("<days>"), &[], "Days since modified"),
            cflag(Some("-empty"), None, None, &[], "Empty files or folders"),
            cflag(Some("-delete"), None, None, &[], "Delete matches"),
        ],
        "apt" | "apt-get" => vec![
            cflag(Some("-y"), Some("--yes"), None, &[], "Auto-answer Yes"),
            cflag(None, Some("--dry-run"), None, &[], "Preview only (no changes)"),
            cflag(None, Some("--no-install-recommends"), None, &[], "Skip extra packages"),
            cflag(Some("-q"), Some("--quiet"), None, &[], "Less output"),
        ],
        "tar" => vec![
            cflag(Some("-x"), Some("--extract"), None, &[], "Extract archive"),
            cflag(Some("-c"), Some("--create"), None, &[], "Create new archive"),
            cflag(Some("-v"), Some("--verbose"), None, &[], "Show files processed"),
            cflag(Some("-z"), Some("--gzip"), None, &[], "Gzip (.tar.gz) format"),
            cflag(Some("-J"), Some("--xz"), None, &[], "XZ (.tar.xz) format"),
            cflag(Some("-t"), Some("--list"), None, &[], "List files inside"),
            cflag(Some("-f"), Some("--file"), Some("<archive>"), &[], "Archive filename"),
            cflag(Some("-C"), Some("--directory"), Some("<dir>"), &[], "Target folder"),
        ],
        "systemctl" => vec![
            cflag(None, Some("--user"), None, &[], "User services only"),
            cflag(None, Some("--now"), None, &[], "Start/stop immediately"),
            cflag(None, Some("--no-pager"), None, &[], "Print without paging"),
            cflag(Some("-l"), Some("--full"), None, &[], "Show full lines"),
        ],
        _ => Vec::new(),
    }
}
