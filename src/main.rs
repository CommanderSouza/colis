mod app;
mod packages;
mod ui;

use std::io::{self, IsTerminal, Write};
use std::os::unix::fs::MetadataExt;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use ratatui::crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyEventKind,
};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{EnterAlternateScreen, enable_raw_mode};
use signal_hook::{consts::SIGINT, flag, low_level};

use app::App;
use packages::{Operation, Source};

const USAGE: &str = "Usage: colis [repo|aur|installed|clean|updates]";

fn main() -> ExitCode {
    let source = match std::env::args().skip(1).collect::<Vec<_>>().as_slice() {
        [] => Source::Repo,
        [mode] => match mode.as_str() {
            "repo" => Source::Repo,
            "aur" => Source::Aur,
            "installed" => Source::Installed,
            "clean" => Source::Clean,
            "updates" => Source::Updates,
            "-V" | "--version" => {
                println!("colis {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            "-h" | "--help" => {
                println!(
                    "Colis — terminal package manager for Arch Linux\n\n{USAGE}\n\nModes:\n  repo       Repositories (default)\n  aur        AUR packages through Paru\n  installed  Installed packages\n  clean      Orphans and package caches\n  updates    Available updates and system upgrade\n\nPress ? inside Colis for keyboard shortcuts."
                );
                return ExitCode::SUCCESS;
            }
            other => return usage_error(&format!("Unknown mode “{other}”.")),
        },
        _ => return usage_error("Give at most one mode."),
    };
    if let Err(error) = check_environment() {
        eprintln!("colis: {error}");
        return ExitCode::FAILURE;
    }
    match run(App::new(source)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("colis: {error}");
            ExitCode::FAILURE
        }
    }
}

fn usage_error(message: &str) -> ExitCode {
    eprintln!("colis: {message}\n{USAGE}");
    ExitCode::from(2)
}

fn check_environment() -> Result<(), &'static str> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err("Colis needs an interactive terminal.");
    }
    // /proc/self belongs to the effective user; Paru refuses to run as root.
    let root = std::fs::metadata("/proc/self").is_ok_and(|proc| proc.uid() == 0);
    if root || std::env::var_os("SUDO_USER").is_some() {
        return Err("Run Colis as your normal user. It asks for sudo when a command needs it.");
    }
    Ok(())
}

fn run(mut app: App) -> io::Result<()> {
    let mut terminal = ratatui::try_init()?;
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        let _ = execute!(io::stdout(), DisableMouseCapture);
        previous(panic);
    }));
    let result = (|| {
        execute!(io::stdout(), EnableMouseCapture)?;
        while !app.quit {
            app.tick();
            terminal.draw(|frame| ui::draw(frame, &mut app))?;
            if event::poll(Duration::from_millis(50))? {
                match event::read()? {
                    Event::Key(key) if key.kind != KeyEventKind::Release => app.key(key),
                    Event::Mouse(mouse) => app.mouse(mouse),
                    _ => {}
                }
            }
            if let Some(operation) = app.operation.take() {
                leave_terminal()?;
                let result = run_operation(operation);
                enable_raw_mode()?;
                execute!(io::stdout(), EnterAlternateScreen, EnableMouseCapture)?;
                terminal.clear()?;
                app.reload(false);
                app.notice = Some(match result {
                    Ok(()) => (false, "Command finished. Reloading package data.".into()),
                    Err(error) => (true, error),
                });
            }
        }
        Ok(())
    })();
    let restored = leave_terminal();
    result.and(restored)
}

fn leave_terminal() -> io::Result<()> {
    let mouse = execute!(io::stdout(), DisableMouseCapture);
    let restore = ratatui::try_restore();
    mouse.and(restore)
}

fn run_operation(operation: Operation) -> packages::Result<()> {
    // Keep Colis alive when Ctrl+C interrupts the foreground package command.
    // Caught signal handlers are reset on exec, so the child still sees SIGINT.
    let signal = flag::register(SIGINT, Arc::new(AtomicBool::new(false)))
        .map_err(|error| error.to_string())?;
    let result = operation.run();
    if let Err(error) = &result {
        eprintln!("\n{error}");
    }
    print!("\nPress Enter to return to Colis… ");
    let _ = io::stdout().flush();
    let _ = io::stdin().read_line(&mut String::new());
    low_level::unregister(signal);
    result
}
