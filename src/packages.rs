use std::collections::BTreeMap;
use std::env;
use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Repo,
    Aur,
    Installed,
    Clean,
    Updates,
}

impl Source {
    pub const ALL: [Self; 5] = [
        Self::Repo,
        Self::Aur,
        Self::Installed,
        Self::Clean,
        Self::Updates,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Repo => "󰏗 Repositories",
            Self::Aur => "󰣇 AUR",
            Self::Installed => "󰄬 Installed",
            Self::Clean => "󰃢 Cleanup",
            Self::Updates => "󰚰 Updates",
        }
    }

    pub fn action(self) -> &'static str {
        match self {
            Self::Repo | Self::Aur => "Install",
            Self::Installed => "Remove",
            Self::Clean => "Review",
            Self::Updates => "Upgrade",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    pub name: String,
    pub version: String,
    pub repo: String,
    pub installed: bool,
}

impl Package {
    fn target(&self) -> String {
        if self.repo.is_empty() {
            self.name.clone()
        } else {
            format!("{}/{}", self.repo, self.name)
        }
    }
}

#[derive(Clone, Copy)]
pub enum Cleanup {
    Orphans,
    Pacman,
    Aur,
}

impl Cleanup {
    pub const ALL: [Self; 3] = [Self::Orphans, Self::Pacman, Self::Aur];

    pub fn name(self) -> &'static str {
        match self {
            Self::Orphans => "󰆴 Orphaned dependencies",
            Self::Pacman => "󰉋 Pacman package cache",
            Self::Aur => "󰣇 Paru build cache",
        }
    }
}

pub fn list(source: Source) -> Result<Vec<Package>> {
    let text = match source {
        Source::Repo => query("pacman", &["-Sl"], false)?,
        Source::Aur => query("paru", &["-Slqa"], false)?,
        Source::Installed => query("pacman", &["-Q"], false)?,
        Source::Clean => return Ok(Vec::new()),
        Source::Updates => return updates(),
    };
    let mut packages = parse_catalog(source, &text);
    if source == Source::Aur {
        // The AUR catalog has names only; foreign packages carry the installed state.
        let foreign = query("pacman", &["-Qm"], true)?;
        mark_installed(&mut packages, &parse_catalog(Source::Installed, &foreign));
    }
    Ok(packages)
}

/// Pending upgrades: repositories through `checkupdates` (a temporary database, no root)
/// and the AUR through Paru. Nothing is synced into the real database.
fn updates() -> Result<Vec<Package>> {
    let repo = query_codes("checkupdates", &[], &[2]).map_err(|error| {
        if error == "checkupdates is not installed." {
            "checkupdates is not installed. Install pacman-contrib to list available updates."
                .into()
        } else {
            error
        }
    })?;
    // The repository column comes from the local sync database; it may stay empty.
    let catalog = parse_catalog(
        Source::Repo,
        &query("pacman", &["-Sl"], false).unwrap_or_default(),
    );
    let repo_of = |name: &str| {
        catalog
            .binary_search_by(|package| package.name.as_str().cmp(name))
            .map(|index| catalog[index].repo.clone())
            .unwrap_or_default()
    };
    let mut packages = parse_updates(&repo, &repo_of);
    match query("paru", &["-Qua"], true) {
        Ok(aur) => packages.extend(parse_updates(&aur, &|_| "aur".to_owned())),
        Err(error) if error == "paru is not installed." => {}
        Err(error) => return Err(error),
    }
    packages.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(packages)
}

fn parse_updates(text: &str, repo_of: &dyn Fn(&str) -> String) -> Vec<Package> {
    text.lines()
        .filter_map(|line| {
            let words: Vec<_> = line.split_whitespace().collect();
            let [name, old, "->", new] = words[..] else {
                return None;
            };
            valid_name(name).then(|| Package {
                name: name.to_owned(),
                version: format!("{old} → {new}"),
                repo: repo_of(name),
                installed: true,
            })
        })
        .collect()
}

fn mark_installed(packages: &mut [Package], installed: &[Package]) {
    for package in packages {
        if let Ok(index) = installed.binary_search_by(|local| local.name.cmp(&package.name)) {
            package.installed = true;
            package.version = installed[index].version.clone();
        }
    }
}

fn parse_catalog(source: Source, text: &str) -> Vec<Package> {
    let mut packages = BTreeMap::new();
    for line in text.lines() {
        let mut words = line.split_whitespace();
        let repo = match source {
            Source::Repo => words.next().unwrap_or_default(),
            _ => "",
        };
        let Some(name) = words.next().filter(|name| valid_name(name)) else {
            continue;
        };
        if !repo.is_empty() && !valid_name(repo) {
            continue;
        }
        let version = words.next().unwrap_or_default();
        let installed = source == Source::Installed
            || words
                .next()
                .is_some_and(|word| word == "[installed]" || word == "[installed:");
        // Pacman lists repositories in configured priority order.
        packages.entry(name.to_owned()).or_insert_with(|| Package {
            name: name.to_owned(),
            version: version.to_owned(),
            repo: repo.to_owned(),
            installed,
        });
    }
    packages.into_values().collect()
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['-', '.'])
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"@._+-".contains(&byte))
}

pub fn details(source: Source, package: &Package) -> Result<String> {
    let target = package.target();
    let (tool, flag) = match source {
        Source::Repo => ("pacman", "-Sii"),
        Source::Aur => ("paru", "-Sia"),
        Source::Installed => ("pacman", "-Qii"),
        Source::Updates => {
            let info = query("pacman", &["-Qii", "--", &package.name], false)?;
            return Ok(format!("Update : {}\n{info}", package.version));
        }
        Source::Clean => unreachable!(),
    };
    query(tool, &[flag, "--", &target], false)
}

pub fn orphans() -> Result<Vec<String>> {
    let output = query("pacman", &["-Qdtq"], true)?;
    names(&output)
}

#[derive(Clone)]
pub enum Operation {
    Install(Source, Vec<String>),
    Remove {
        targets: Vec<String>,
        planned: Vec<String>,
        orphans: bool,
    },
    PacmanCache,
    AurCache,
    Upgrade {
        paru: bool,
    },
}

pub struct Review {
    pub operation: Operation,
    pub summary: String,
}

impl Review {
    pub fn new(source: Source, packages: &[Package], cleanup: Cleanup) -> Result<Self> {
        if source == Source::Clean {
            return match cleanup {
                Cleanup::Orphans => {
                    let targets = orphans()?;
                    if targets.is_empty() {
                        return Err("There are no orphaned dependencies.".into());
                    }
                    removal(targets, true)
                }
                Cleanup::Pacman => {
                    let older = cache_preview(&["-dvk2"])?;
                    let uninstalled = cache_preview(&["-dvuk0"])?;
                    Ok(Self {
                        operation: Operation::PacmanCache,
                        summary: format!("Keep two versions of installed packages and drop all versions of uninstalled packages.\n\nCommands:\n  sudo paccache -rk2\n  sudo paccache -ruk0\n\nOlder cache entries:\n{older}\nUninstalled package entries (may overlap):\n{uninstalled}"),
                    })
                }
                Cleanup::Aur => Ok(Self {
                    operation: Operation::AurCache,
                    summary: "Let paru review cached AUR builds. Pacman’s package cache is handled separately.\n\nCommand:\n  paru -Sc --aur".into(),
                }),
            };
        }
        if source == Source::Updates {
            return upgrade_review(packages);
        }
        let targets: Vec<_> = packages.iter().map(Package::target).collect();
        if source == Source::Installed {
            return removal(targets, false);
        }
        let summary = match source {
            Source::Repo => install_summary(&targets)?,
            _ => aur_summary(packages),
        };
        let operation = Operation::Install(source, targets);
        let (tool, args) = &operation.commands()[0];
        let summary = format!("{summary}\n\nCommand:\n  {tool} {}", args.join(" "));
        Ok(Self { operation, summary })
    }
}

fn upgrade_review(packages: &[Package]) -> Result<Review> {
    if packages.is_empty() {
        return Err("There are no updates to apply. Press F5 to check again.".into());
    }
    let paru = Path::new("/usr/bin/paru").is_file();
    let operation = Operation::Upgrade { paru };
    let (tool, args) = &operation.commands()[0];
    let width = packages
        .iter()
        .map(|package| package.name.len())
        .max()
        .unwrap_or(0);
    let rows = packages
        .iter()
        .map(|package| {
            let repo = if package.repo.is_empty() {
                ""
            } else {
                &package.repo
            };
            format!("  {:width$}  {}  {repo}", package.name, package.version)
        })
        .collect::<Vec<_>>()
        .join("\n");
    let aur = if paru { " and the AUR" } else { "" };
    let summary = format!(
        "Upgrade {} (system upgrade of the repositories{aur}):\n\n{rows}\n\nThe command syncs the package databases first, so it can include newer versions than this list. Pacman shows the final plan and asks before it changes anything.\n\nCommand:\n  {tool} {}",
        count(packages.len(), "package", "packages"),
        args.join(" ")
    );
    Ok(Review { operation, summary })
}

/// Lists what Pacman would install, dependencies included, without a lock or root.
fn install_summary(targets: &[String]) -> Result<String> {
    let mut args = vec!["-Sp", "--needed", "--print-format", "%r/%n %v %s", "--"];
    args.extend(targets.iter().map(String::as_str));
    let plan = parse_install_plan(&query("pacman", &args, false)?)?;
    let wanted: Vec<&str> = targets.iter().map(|target| base_name(target)).collect();
    let skipped: Vec<&str> = wanted
        .iter()
        .copied()
        .filter(|name| !plan.iter().any(|entry| base_name(&entry.target) == *name))
        .collect();
    if plan.is_empty() {
        return Err(format!(
            "Already installed and up to date: {}.",
            skipped.join(", ")
        ));
    }
    let dependencies = plan
        .iter()
        .filter(|entry| !wanted.contains(&base_name(&entry.target)))
        .count();
    let packages = plan.len() - dependencies;
    let mut heading = format!("Install {}", count(packages, "package", "packages"));
    if dependencies > 0 {
        heading += &format!(" and {}", count(dependencies, "dependency", "dependencies"));
    }
    let total = plan.iter().map(|entry| entry.size).sum();
    let width = plan
        .iter()
        .map(|entry| entry.target.len())
        .max()
        .unwrap_or(0);
    let rows = plan
        .iter()
        .map(|entry| {
            let dependency = !wanted.contains(&base_name(&entry.target));
            format!(
                "{} {:width$}  {}{}",
                if dependency { "+" } else { " " },
                entry.target,
                entry.version,
                if dependency { "  dependency" } else { "" }
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut summary = format!(
        "{heading}, up to {} to download:\n\n{rows}",
        human_size(total)
    );
    if !skipped.is_empty() {
        summary += &format!("\n\nAlready up to date, skipped: {}", skipped.join(", "));
    }
    Ok(summary)
}

fn aur_summary(packages: &[Package]) -> String {
    let rows = packages
        .iter()
        .map(|package| {
            if package.installed && !package.version.is_empty() {
                format!("  {}  (installed {})", package.name, package.version)
            } else {
                format!("  {}", package.name)
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "AUR packages:\n{rows}\n\nParu shows the build plan and asks you to review the PKGBUILDs before it builds anything."
    )
}

struct Planned {
    target: String,
    version: String,
    size: u64,
}

fn parse_install_plan(text: &str) -> Result<Vec<Planned>> {
    let mut plan = Vec::new();
    for line in text.lines().map(str::trim) {
        // Pacman 6 prints nothing when --needed skips every target; other versions say so.
        if line.is_empty() || line == "there is nothing to do" {
            continue;
        }
        let words: Vec<&str> = line.split_whitespace().collect();
        let [target, version, size] = words[..] else {
            return Err(format!("Unexpected output from pacman: {line}"));
        };
        let valid = target
            .split_once('/')
            .is_some_and(|(repo, name)| valid_name(repo) && valid_name(name));
        let Some(size) = size.parse().ok().filter(|_| valid) else {
            return Err(format!("Unexpected output from pacman: {line}"));
        };
        plan.push(Planned {
            target: target.to_owned(),
            version: version.to_owned(),
            size,
        });
    }
    Ok(plan)
}

fn base_name(target: &str) -> &str {
    target.rsplit_once('/').map_or(target, |(_, name)| name)
}

fn count(number: usize, one: &str, many: &str) -> String {
    format!("{number} {}", if number == 1 { one } else { many })
}

fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

fn removal(targets: Vec<String>, orphans: bool) -> Result<Review> {
    let planned = removal_plan(&targets)?;
    let mut args = vec!["-Qi", "--"];
    args.extend(planned.iter().map(String::as_str));
    let details = query("pacman", &args, false)?;
    let metadata = details
        .lines()
        .filter(|line| {
            line.is_empty()
                || line.split_once(':').is_some_and(|(field, _)| {
                    matches!(field.trim(), "Name" | "Install Reason" | "Required By")
                })
        })
        .collect::<Vec<_>>()
        .join("\n");
    let summary = format!(
        "Removal targets, including unused dependencies ({}):\n{}\n\nCommand (does not save modified config as .pacsave):\n  sudo pacman -Rns -- {}\n\n{}",
        planned.len(),
        planned.join(", "),
        targets.join(" "),
        metadata.trim_end()
    );
    Ok(Review {
        operation: Operation::Remove {
            targets,
            planned,
            orphans,
        },
        summary,
    })
}

fn removal_plan(targets: &[String]) -> Result<Vec<String>> {
    check_protected(targets)?;
    let mut args = vec!["-Rsp", "--print-format", "%n", "--"];
    args.extend(targets.iter().map(String::as_str));
    let mut planned = names(&query("pacman", &args, false)?)?;
    check_protected(&planned)?;
    planned.sort_unstable();
    if targets.is_empty() || targets.iter().any(|target| !planned.contains(target)) {
        return Err("Pacman did not return a complete removal plan.".into());
    }
    Ok(planned)
}

fn check_protected(targets: &[String]) -> Result<()> {
    const PROTECTED: &[&str] = &[
        "base",
        "base-devel",
        "linux",
        "linux-headers",
        "linux-lts",
        "linux-lts-headers",
        "linux-zen",
        "linux-zen-headers",
        "nvidia-utils",
        "nvidia-settings",
        "nvidia-open",
        "mesa",
        "limine",
        "limine-snapper-sync",
        "limine-mkinitcpio-hook",
        "snapper",
        "snap-pac",
        "systemd",
        "pipewire",
        "wireplumber",
        "fish",
        "umbriel",
        "keyd",
        "noctalia",
        "pacman",
        "sudo",
        "glibc",
        "mkinitcpio",
        "colis",
        "greetd",
        "lib32-mesa",
    ];
    if let Some(name) = targets.iter().find(|name| {
        PROTECTED.contains(&name.as_str())
            || [
                "linux-cachyos",
                "linux-firmware",
                "nvidia-",
                "lib32-nvidia-",
                "systemd-",
                "pipewire-",
                "noctalia-",
                "greetd-",
            ]
            .iter()
            .any(|prefix| name.starts_with(prefix))
    }) {
        return Err(format!("Removal includes protected package {name}."));
    }
    Ok(())
}

impl Operation {
    fn commands(&self) -> Vec<(&'static str, Vec<String>)> {
        let args = |values: &[&str]| {
            values
                .iter()
                .map(|value| (*value).to_owned())
                .collect::<Vec<_>>()
        };
        match self {
            Self::Install(Source::Repo, targets) => {
                let mut command = args(&["pacman", "-S", "--needed", "--"]);
                command.extend(targets.iter().cloned());
                vec![("sudo", command)]
            }
            Self::Install(_, targets) => {
                let mut command = args(&["-S", "--aur", "--needed", "--"]);
                command.extend(targets.iter().cloned());
                vec![("paru", command)]
            }
            Self::Remove { targets, .. } => {
                let mut command = args(&["pacman", "-Rns", "--"]);
                command.extend(targets.iter().cloned());
                vec![("sudo", command)]
            }
            Self::PacmanCache => vec![
                ("sudo", args(&["paccache", "-rk2"])),
                ("sudo", args(&["paccache", "-ruk0"])),
            ],
            Self::AurCache => vec![("paru", args(&["-Sc", "--aur"]))],
            Self::Upgrade { paru: true } => vec![("paru", args(&["-Syu"]))],
            Self::Upgrade { paru: false } => vec![("sudo", args(&["pacman", "-Syu"]))],
        }
    }

    pub fn run(&self) -> Result<()> {
        if let Self::Remove {
            targets,
            planned,
            orphans: only_orphans,
        } = self
        {
            if *only_orphans {
                let available = orphans()?;
                if targets.iter().any(|name| !available.contains(name)) {
                    return Err("Orphan list changed. Review the cleanup again.".into());
                }
            }
            if removal_plan(targets)? != *planned {
                return Err("Removal targets changed. Review the transaction again.".into());
            }
        }

        let result = self.run_commands();
        if matches!(
            self,
            Self::Install(..) | Self::Remove { .. } | Self::Upgrade { .. }
        ) {
            refresh_package_lists();
        }
        if result.is_ok() && matches!(self, Self::Remove { .. }) {
            match orphans() {
                Ok(names) if names.is_empty() => println!("\nNo orphaned dependencies remain."),
                Ok(names) => println!("\nOrphaned dependencies to review: {}", names.join(", ")),
                Err(error) => eprintln!("\nCould not list orphans: {error}"),
            }
            println!("Check ~/.config, ~/.local/share, ~/.local/bin and dotfiles for leftovers.");
        }
        result
    }

    fn run_commands(&self) -> Result<()> {
        for (tool, args) in self.commands() {
            println!("\n  $ {tool} {}\n", args.join(" "));
            io::stdout().flush().map_err(|error| error.to_string())?;
            let mut command = Command::new(format!("/usr/bin/{tool}"));
            if tool == "paru" {
                command.env("PATH", system_path());
            }
            let status = command
                .args(&args)
                .status()
                .map_err(|error| format!("Could not start {tool}: {error}"))?;
            if !status.success() {
                // Name the program sudo ran, so a cancelled prompt reads as pacman's answer.
                let name = if tool == "sudo" { &args[0] } else { tool };
                return Err(match status.code() {
                    Some(code) => format!("{name} stopped with exit code {code}."),
                    None => format!("{name} was interrupted."),
                });
            }
        }
        Ok(())
    }
}

fn cache_preview(args: &[&str]) -> Result<String> {
    query("paccache", args, false)
}

fn refresh_package_lists() {
    let config = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
    let Some(hook) = config
        .map(|dir| dir.join("fish/functions/pkglist-update.fish"))
        .filter(|path| path.is_file())
    else {
        return;
    };
    // Optional local hook; other Arch installations need no Fish dependency.
    let result = Command::new("/usr/bin/fish")
        .args([
            "--no-config",
            "-c",
            "source \"$argv[1]\"; and pkglist-update",
        ])
        .arg(hook)
        .status();
    match result {
        Ok(status) if status.success() => {}
        Ok(status) => eprintln!("Could not refresh the local package lists: {status}"),
        Err(error) => eprintln!("Could not refresh the local package lists: {error}"),
    }
}

fn names(text: &str) -> Result<Vec<String>> {
    text.lines()
        .map(|name| {
            valid_name(name)
                .then(|| name.to_owned())
                .ok_or_else(|| "Unexpected output from pacman.".into())
        })
        .collect()
}

fn system_path() -> OsString {
    let mut path = OsString::from("/usr/bin");
    if let Some(value) = env::var_os("PATH") {
        path.push(":");
        path.push(value);
    }
    path
}

fn query(tool: &str, args: &[&str], allow_empty: bool) -> Result<String> {
    query_codes(tool, args, if allow_empty { &[1] } else { &[] })
}

/// Runs a read-only tool. An empty answer with one of `empty_codes` means "nothing found".
fn query_codes(tool: &str, args: &[&str], empty_codes: &[i32]) -> Result<String> {
    let seconds = if tool == "paru" && args == ["-Slqa"] {
        60
    } else {
        30
    };
    let mut command = Command::new("/usr/bin/timeout");
    command
        .arg(format!("{seconds}s"))
        .arg(program(tool))
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null());
    if tool == "paru" {
        // Preserve the existing wrapper's system-toolchain behavior for paru's children.
        command.env("PATH", system_path());
    }
    let output = command
        .output()
        .map_err(|error| format!("{tool}: {error}"))?;
    if output.status.success()
        || (output
            .status
            .code()
            .is_some_and(|code| empty_codes.contains(&code))
            && output.stdout.is_empty()
            && output.stderr.is_empty())
    {
        return Ok(terminal_text(&output.stdout));
    }
    let error = terminal_text(&output.stderr);
    match output.status.code() {
        Some(124) => Err(format!("{tool} did not respond within {seconds} seconds.")),
        // timeout(1) exits 127 when the program is missing.
        Some(127) => Err(format!("{tool} is not installed.")),
        _ if error.trim().is_empty() => Err(format!("{tool}: {}", output.status)),
        _ => Err(error.trim().to_owned()),
    }
}

#[cfg(not(test))]
fn program(tool: &str) -> PathBuf {
    PathBuf::from(tool)
}

/// Tests read the fake tools in tests/fixtures and never the real package databases.
/// A tool without a fixture fails instead of falling back to the system one.
#[cfg(test)]
fn program(tool: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(tool)
}

fn terminal_text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}

#[cfg(test)]
mod tests;
