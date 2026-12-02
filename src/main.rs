mod app;
mod document;
mod fs_ops;
mod panel;
mod platform;
mod ui;

use std::{
    env,
    io::{self, IsTerminal, Stdout},
    process::ExitCode,
    time::Duration,
};

use crossterm::{
    cursor::{Hide, Show},
    event::{self, DisableMouseCapture, EnableMouseCapture, Event, KeyEventKind},
    execute,
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{Terminal, backend::CrosstermBackend};

use crate::{app::App, ui::Layout};

const APP_NAME: &str = env!("APP_DISPLAY_NAME");
const USAGE: &str = concat!(
    "Usage: ",
    env!("CARGO_PKG_NAME"),
    " [LEFT_DIRECTORY] [RIGHT_DIRECTORY]"
);

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{APP_NAME}: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> io::Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args.len() == 1 {
        if args[0] == "--help" || args[0] == "-h" {
            println!(
                "{APP_NAME} {}\n\n{USAGE}\n\nA dual-pane terminal file manager. Press F1 for keyboard help.",
                env!("CARGO_PKG_VERSION")
            );
            return Ok(());
        }
        if args[0] == "--version" || args[0] == "-V" {
            println!("{APP_NAME} {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
    }
    let directories = if args.first().is_some_and(|argument| argument == "--") {
        &args[1..]
    } else {
        &args[..]
    };
    if directories.len() > 2 {
        return Err(io::Error::other(USAGE));
    }
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(io::Error::other(format!(
            "Start {APP_NAME} in an interactive terminal."
        )));
    }
    let current = env::current_dir()?;
    let [left, right] = [0, 1].map(|index| {
        directories
            .get(index)
            .map_or_else(|| Ok(current.clone()), std::path::absolute)
    });
    let mut app = App::new(left?, right?)?;
    let mut mode = TerminalMode::enter()?;
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    interact(&mut app, &mut terminal, &mut mode)
}

fn interact(
    app: &mut App,
    terminal: &mut Terminal<CrosstermBackend<Stdout>>,
    mode: &mut TerminalMode,
) -> io::Result<()> {
    while !app.quit {
        app.update_job();
        if let Some(directory) = app.shell.take() {
            mode.restore()?;
            let result = platform::shell(&directory);
            *mode = TerminalMode::enter()?;
            terminal.clear()?;
            app.reload();
            if let Err(error) = result {
                app.error(format!("Could not open the shell. {error}"));
            }
        }
        let mut layout = Layout::new(Default::default(), app);
        terminal.draw(|frame| {
            layout = Layout::new(frame.area(), app);
            layout.reveal(app);
            ui::draw(frame, app, &layout);
        })?;
        if app.busy() && !event::poll(Duration::from_millis(80))? {
            continue;
        }
        match event::read()? {
            Event::Key(key) if key.kind != KeyEventKind::Release => app.key(key, &layout),
            Event::Mouse(mouse) => app.mouse(mouse, &layout),
            _ => {}
        }
    }
    mode.restore()
}

struct TerminalMode {
    active: bool,
}

impl TerminalMode {
    fn enter() -> io::Result<Self> {
        terminal::enable_raw_mode()?;
        let mode = Self { active: true };
        execute!(io::stdout(), EnterAlternateScreen, EnableMouseCapture, Hide)?;
        Ok(mode)
    }

    fn restore(&mut self) -> io::Result<()> {
        if !self.active {
            return Ok(());
        }
        self.active = false;
        let screen = execute!(
            io::stdout(),
            DisableMouseCapture,
            LeaveAlternateScreen,
            Show
        );
        let raw = terminal::disable_raw_mode();
        screen.and(raw)
    }
}

impl Drop for TerminalMode {
    fn drop(&mut self) {
        let _ = self.restore();
    }
}
