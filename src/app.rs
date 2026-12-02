use std::{
    ffi::OsString,
    fs, io,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

use crate::{
    document::{self, Editor, Viewer},
    fs_ops::{self, Job, Operation},
    panel::{Panel, Sort},
    platform,
    ui::Layout,
};

#[derive(Clone, Copy)]
pub enum Action {
    Help,
    Quick,
    View,
    Edit,
    NewFile,
    Copy,
    Move,
    Rename,
    Mkdir,
    Delete,
    Menu,
    Quit,
    Location,
    Drives(usize),
    Filter,
    Sort,
    Hidden,
    MatchOther,
    Swap,
    ClearMarks,
    Refresh,
    Shell,
}

pub const FUNCTION_KEYS: [(&str, Action); 10] = [
    ("Help", Action::Help),
    ("Quick", Action::Quick),
    ("View", Action::View),
    ("Edit", Action::Edit),
    ("Copy", Action::Copy),
    ("Move", Action::Move),
    ("Mkdir", Action::Mkdir),
    ("Delete", Action::Delete),
    ("Menu", Action::Menu),
    ("Quit", Action::Quit),
];

const QUICK_ACTIONS: &[(&str, Action)] = &[
    ("Go to directory     Ctrl+L", Action::Location),
    ("Choose drive        Alt+D", Action::Drives(2)),
    ("Filter panel        /", Action::Filter),
    ("Sort panel", Action::Sort),
    ("Toggle hidden       Ctrl+H", Action::Hidden),
    ("Match other panel   Alt+I", Action::MatchOther),
    ("Swap panels         Ctrl+U", Action::Swap),
    ("Clear marks         Ctrl+K", Action::ClearMarks),
    ("Refresh panels      Ctrl+R", Action::Refresh),
    ("Open shell          Ctrl+O", Action::Shell),
];

const MENU_ACTIONS: &[(&str, Action)] = &[
    ("View file           F3", Action::View),
    ("Edit text           F4", Action::Edit),
    ("New text file       Shift+F4", Action::NewFile),
    ("Copy                F5", Action::Copy),
    ("Move                F6", Action::Move),
    ("Rename              Shift+F6", Action::Rename),
    ("New directory       F7", Action::Mkdir),
    ("Delete              F8", Action::Delete),
    ("Panel commands      F2", Action::Quick),
    ("Help                F1", Action::Help),
    ("Quit                F10", Action::Quit),
];

pub struct Notice {
    pub text: String,
    pub error: bool,
}

pub struct App {
    pub panels: [Panel; 2],
    pub active: usize,
    pub screen: Screen,
    pub notice: Option<Notice>,
    pub quit: bool,
    pub shell: Option<PathBuf>,
    job: Option<RunningJob>,
    search: Option<(String, Instant)>,
    click: Option<(u16, u16, Instant)>,
}

pub enum Screen {
    Panels,
    Help { top: usize },
    Prompt(Prompt),
    Menu(Menu),
    Delete(Vec<PathBuf>),
    Viewer(Viewer),
    Editor { editor: Editor, discard: bool },
}

pub struct Menu {
    pub title: &'static str,
    pub options: Vec<(String, Choice)>,
    pub selected: usize,
}

pub enum Choice {
    Action(Action),
    Drive { panel: usize, path: PathBuf },
    Sort(Sort),
}

pub struct Prompt {
    pub title: &'static str,
    pub description: String,
    pub value: String,
    pub cursor: usize,
    pub replace: bool,
    kind: PromptKind,
}

enum PromptKind {
    Location,
    Mkdir,
    NewFile,
    Filter,
    Target {
        sources: Vec<PathBuf>,
        operation: Operation,
        default: PathBuf,
        rename: bool,
    },
}

enum JobEvent {
    Progress(usize),
    Finished(Result<usize, String>),
}

struct RunningJob {
    events: Receiver<JobEvent>,
    operation: Operation,
    panel: usize,
    names: Vec<OsString>,
    cancelled: Arc<AtomicBool>,
}

impl App {
    pub fn new(left: PathBuf, right: PathBuf) -> io::Result<Self> {
        Ok(Self {
            panels: [open_panel(left)?, open_panel(right)?],
            active: 0,
            screen: Screen::Panels,
            notice: None,
            quit: false,
            shell: None,
            job: None,
            search: None,
            click: None,
        })
    }

    fn panel(&self) -> &Panel {
        &self.panels[self.active]
    }

    fn panel_mut(&mut self) -> &mut Panel {
        &mut self.panels[self.active]
    }

    pub fn message(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice {
            text: text.into(),
            error: false,
        });
    }

    pub fn error(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice {
            text: text.into(),
            error: true,
        });
    }

    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    pub fn update_job(&mut self) {
        while let Some(job) = &self.job {
            match job.events.try_recv() {
                Ok(JobEvent::Progress(completed)) => {
                    self.panels[job.panel].unmark(&job.names[completed - 1]);
                    if !job.cancelled.load(Ordering::Relaxed) {
                        self.message(format!(
                            "{} · {completed}/{} completed   Esc Cancel",
                            job.operation.label(),
                            job.names.len()
                        ));
                    }
                }
                Ok(JobEvent::Finished(result)) => {
                    let operation = job.operation;
                    self.job = None;
                    self.reload();
                    match result {
                        Ok(completed) => {
                            let verb = match operation {
                                Operation::Copy => "Copied",
                                Operation::Move => "Moved",
                                Operation::Delete => "Deleted",
                            };
                            self.message(format!("{verb} {}", item_count(completed)));
                        }
                        Err(error) => self.error(error),
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.job = None;
                    self.reload();
                    self.error("The file operation stopped unexpectedly. Check the source and destination.");
                }
            }
        }
    }

    fn start_job(
        &mut self,
        operation: Operation,
        sources: Vec<PathBuf>,
        target: Option<PathBuf>,
        exact_target: bool,
    ) -> io::Result<()> {
        let total = sources.len();
        let names = sources
            .iter()
            .map(|path| path.file_name().unwrap_or_default().to_owned())
            .collect();
        let cancelled = Arc::new(AtomicBool::new(false));
        let cancel_flag = Arc::clone(&cancelled);
        let (sender, events) = mpsc::channel();
        thread::Builder::new()
            .name("file-operation".into())
            .spawn(move || {
                let result = Job {
                    operation,
                    sources,
                    target,
                    exact_target,
                }
                .run(
                    |count| {
                        let _ = sender.send(JobEvent::Progress(count));
                    },
                    || cancel_flag.load(Ordering::Relaxed),
                );
                let _ = sender.send(JobEvent::Finished(result));
            })?;
        self.job = Some(RunningJob {
            events,
            operation,
            panel: self.active,
            names,
            cancelled,
        });
        self.message(format!(
            "{} · 0/{total} completed   Esc Cancel",
            operation.label()
        ));
        Ok(())
    }

    pub fn key(&mut self, key: KeyEvent, layout: &Layout) {
        if let Some(job) = &self.job {
            if key.code == KeyCode::Esc {
                job.cancelled.store(true, Ordering::Relaxed);
                self.message("Cancelling after the current filesystem step…");
            }
            return;
        }
        self.notice = None;
        match std::mem::replace(&mut self.screen, Screen::Panels) {
            Screen::Panels => self.panel_key(key, layout),
            Screen::Help { mut top } => match key.code {
                KeyCode::Esc | KeyCode::F(1) | KeyCode::F(10) | KeyCode::Enter => {}
                code => {
                    scroll(
                        &mut top,
                        code,
                        layout.document.height as usize,
                        crate::ui::HELP.len(),
                    );
                    self.screen = Screen::Help { top };
                }
            },
            Screen::Prompt(mut prompt) => match key.code {
                KeyCode::Esc => {}
                KeyCode::Enter => {
                    if let Err(error) = self.submit(&prompt) {
                        self.error(error.to_string());
                        self.screen = Screen::Prompt(prompt);
                    }
                }
                _ => {
                    prompt.key(key);
                    self.screen = Screen::Prompt(prompt);
                }
            },
            Screen::Menu(mut menu) => match key.code {
                KeyCode::Esc | KeyCode::F(10) => {}
                KeyCode::Enter => self.choose(menu),
                code => {
                    let last = menu.options.len().saturating_sub(1);
                    menu.selected = match code {
                        KeyCode::Up if menu.selected == 0 => last,
                        KeyCode::Up => menu.selected - 1,
                        KeyCode::Down if menu.selected == last => 0,
                        KeyCode::Down => menu.selected + 1,
                        KeyCode::Home => 0,
                        KeyCode::End => last,
                        _ => menu.selected,
                    };
                    self.screen = Screen::Menu(menu);
                }
            },
            Screen::Delete(sources) => match key.code {
                KeyCode::Char('y' | 'Y') => {
                    if let Err(error) = self.start_job(Operation::Delete, sources, None, false) {
                        self.error(error.to_string());
                    }
                }
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('n' | 'N') | KeyCode::F(10) => {}
                _ => self.screen = Screen::Delete(sources),
            },
            Screen::Viewer(mut viewer) => match key.code {
                KeyCode::Esc | KeyCode::F(10) => {}
                code => {
                    viewer.key(code, layout.document.height.max(1) as usize);
                    self.screen = Screen::Viewer(viewer);
                }
            },
            Screen::Editor {
                mut editor,
                mut discard,
            } => {
                if discard {
                    match key.code {
                        KeyCode::Char('y' | 'Y') => return,
                        KeyCode::Char('n' | 'N') | KeyCode::Esc | KeyCode::Enter => discard = false,
                        _ => {}
                    }
                } else {
                    match key.code {
                        KeyCode::Esc | KeyCode::F(10) if !editor.dirty => return,
                        KeyCode::Esc | KeyCode::F(10) => discard = true,
                        KeyCode::F(2) => self.save(&mut editor),
                        KeyCode::Char('s' | 'S') if key.modifiers == KeyModifiers::CONTROL => {
                            self.save(&mut editor)
                        }
                        _ => editor.key(key, layout.document.height.max(1) as usize),
                    }
                }
                self.screen = Screen::Editor { editor, discard };
            }
        }
    }

    fn panel_key(&mut self, key: KeyEvent, layout: &Layout) {
        let modifiers = key.modifiers;
        let page = layout.rows[self.active].height.max(1) as usize;
        let old_selection = self.panel().selected;
        let action = match (key.code, modifiers) {
            (KeyCode::F(1), KeyModifiers::ALT) => Action::Drives(0),
            (KeyCode::F(2), KeyModifiers::ALT) => Action::Drives(1),
            (KeyCode::F(4), KeyModifiers::SHIFT) | (KeyCode::F(14), _) => Action::NewFile,
            (KeyCode::F(6), KeyModifiers::SHIFT) | (KeyCode::F(16), _) => Action::Rename,
            (KeyCode::F(number @ 1..=10), _) => FUNCTION_KEYS[(number - 1) as usize].1,
            (KeyCode::Char('c' | 'q'), KeyModifiers::CONTROL) => Action::Quit,
            (KeyCode::Char('l'), KeyModifiers::CONTROL) => Action::Location,
            (KeyCode::Char('d'), KeyModifiers::ALT) => Action::Drives(self.active),
            (KeyCode::Char('h'), KeyModifiers::CONTROL) => Action::Hidden,
            (KeyCode::Char('i'), KeyModifiers::ALT) => Action::MatchOther,
            (KeyCode::Char('k'), KeyModifiers::CONTROL) => Action::ClearMarks,
            (KeyCode::Char('o'), KeyModifiers::CONTROL) => Action::Shell,
            (KeyCode::Char('r'), KeyModifiers::CONTROL) => Action::Refresh,
            (KeyCode::Char('u'), KeyModifiers::CONTROL) => Action::Swap,
            (KeyCode::Char('/'), _) => Action::Filter,
            (code, _) => {
                let typed = matches!(code, KeyCode::Char(character) if character != ' ' && document::text_key(key));
                if !typed {
                    self.search = None;
                }
                match code {
                    KeyCode::Tab | KeyCode::BackTab => self.active = 1 - self.active,
                    KeyCode::Up => self.panel_mut().select(old_selection.saturating_sub(1)),
                    KeyCode::Down => self.panel_mut().select(old_selection + 1),
                    KeyCode::PageUp => self.panel_mut().select(old_selection.saturating_sub(page)),
                    KeyCode::PageDown => self.panel_mut().select(old_selection + page),
                    KeyCode::Home => self.panel_mut().select(0),
                    KeyCode::End => self.panel_mut().select(usize::MAX),
                    KeyCode::Enter => self.enter(),
                    KeyCode::Backspace => self.parent(),
                    KeyCode::Insert | KeyCode::Char(' ') => self.panel_mut().toggle_mark(),
                    KeyCode::Delete => self.action(Action::Delete),
                    KeyCode::Esc => {
                        self.panel_mut().filter.clear();
                        self.panel_mut().apply_options();
                    }
                    KeyCode::Char(character) if typed => self.search(character),
                    _ => {}
                }
                return;
            }
        };
        self.action(action);
    }

    pub fn mouse(&mut self, mouse: MouseEvent, layout: &Layout) {
        if self.busy() {
            return;
        }
        let delta = match mouse.kind {
            MouseEventKind::ScrollUp => -3,
            MouseEventKind::ScrollDown => 3,
            _ => 0,
        };
        if let Screen::Viewer(viewer) = &mut self.screen {
            if delta != 0 {
                viewer.top = viewer.top.saturating_add_signed(delta).min(
                    viewer
                        .rows()
                        .saturating_sub(layout.document.height as usize),
                );
            }
            return;
        }
        if !matches!(self.screen, Screen::Panels) {
            return;
        }
        if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
            for (index, rect) in layout.keys.iter().enumerate() {
                if crate::ui::contains(*rect, mouse.column, mouse.row) {
                    self.notice = None;
                    self.action(FUNCTION_KEYS[index].1);
                    return;
                }
            }
        }
        for index in 0..2 {
            if !crate::ui::contains(layout.panels[index], mouse.column, mouse.row) {
                continue;
            }
            if delta != 0 {
                self.active = index;
                let selection = self.panel().selected.saturating_add_signed(delta);
                self.panel_mut().select(selection);
            } else if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
                self.active = index;
                let rows = layout.rows[index];
                if crate::ui::contains(rows, mouse.column, mouse.row) {
                    let row = self.panel().top + (mouse.row - rows.y) as usize;
                    if row < self.panel().len() {
                        self.panel_mut().select(row);
                        let clicked_twice = self.click.is_some_and(|(x, y, time)| {
                            x == mouse.column
                                && y == mouse.row
                                && time.elapsed() < Duration::from_millis(400)
                        });
                        if clicked_twice {
                            self.click = None;
                            self.enter();
                        } else {
                            self.click = Some((mouse.column, mouse.row, Instant::now()));
                        }
                    }
                }
            }
            break;
        }
    }

    fn action(&mut self, action: Action) {
        self.search = None;
        match action {
            Action::Help => self.screen = Screen::Help { top: 0 },
            Action::Quick => self.menu("Panel commands", QUICK_ACTIONS),
            Action::Menu => self.menu("File commands", MENU_ACTIONS),
            Action::Quit => self.quit = true,
            Action::View | Action::Edit => {
                let Some(path) = self.panel().current_path() else {
                    self.error("Choose a file first.");
                    return;
                };
                let result = if matches!(action, Action::View) {
                    Viewer::open(path).map(Screen::Viewer)
                } else {
                    Editor::open(path).map(|editor| Screen::Editor {
                        editor,
                        discard: false,
                    })
                };
                match result {
                    Ok(screen) => self.screen = screen,
                    Err(error) => self.error(error.to_string()),
                }
            }
            Action::Copy => self.target(Operation::Copy, false),
            Action::Move => self.target(Operation::Move, false),
            Action::Rename => self.target(Operation::Move, true),
            Action::NewFile => self.prompt(
                "New text file",
                "Enter a file name or path.",
                "",
                PromptKind::NewFile,
            ),
            Action::Mkdir => self.prompt(
                "New directory",
                "Enter a name or path.",
                "",
                PromptKind::Mkdir,
            ),
            Action::Location => {
                let current = fs_ops::display_path(&self.panel().directory);
                self.prompt(
                    "Go to directory",
                    "Enter a local or network path.",
                    &current,
                    PromptKind::Location,
                );
            }
            Action::Filter => {
                let current = self.panel().filter.clone();
                self.prompt(
                    "Filter panel",
                    "Show names containing this text. Leave blank to clear.",
                    &current,
                    PromptKind::Filter,
                );
            }
            Action::Sort => {
                self.screen = Screen::Menu(Menu {
                    title: "Sort panel",
                    options: Sort::ALL
                        .into_iter()
                        .map(|sort| (sort.label().to_owned(), Choice::Sort(sort)))
                        .collect(),
                    selected: Sort::ALL
                        .iter()
                        .position(|sort| sort.label() == self.panel().sort.label())
                        .unwrap_or_default(),
                });
            }
            Action::Drives(panel) => {
                let panel = if panel < 2 { panel } else { self.active };
                self.screen = Screen::Menu(Menu {
                    title: if panel == 0 {
                        "Left panel drive"
                    } else {
                        "Right panel drive"
                    },
                    options: platform::drives()
                        .into_iter()
                        .map(|name| {
                            (
                                name.clone(),
                                Choice::Drive {
                                    panel,
                                    path: name.into(),
                                },
                            )
                        })
                        .collect(),
                    selected: 0,
                });
            }
            Action::Delete => {
                let sources = self.panel().sources();
                if sources.is_empty() {
                    self.error("Choose an item first.");
                } else {
                    self.screen = Screen::Delete(sources);
                }
            }
            Action::Hidden => {
                let panel = self.panel_mut();
                panel.show_hidden = !panel.show_hidden;
                panel.apply_options();
                let visible = panel.show_hidden;
                self.message(if visible {
                    "Showing hidden items"
                } else {
                    "Hiding hidden items"
                });
            }
            Action::MatchOther => {
                self.go(self.active, self.panels[1 - self.active].directory.clone())
            }
            Action::Swap => self.panels.swap(0, 1),
            Action::ClearMarks => self.panel_mut().clear_marks(),
            Action::Refresh => self.reload(),
            Action::Shell => self.shell = Some(self.panel().directory.clone()),
        }
    }

    fn target(&mut self, operation: Operation, rename: bool) {
        let sources: Vec<_> = if rename {
            self.panel().current_path().into_iter().collect()
        } else {
            self.panel().sources()
        };
        let Some(first) = sources.first() else {
            self.error("Choose an item first.");
            return;
        };
        let (title, description, initial, default) = if rename {
            (
                "Rename",
                "Enter a new name or exact path.".to_owned(),
                first
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                first.clone(),
            )
        } else {
            let default = self.panels[1 - self.active].directory.clone();
            let description = if sources.len() == 1 {
                first
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            } else {
                item_count(sources.len())
            };
            (
                operation.label(),
                format!("{description}  →  Destination"),
                fs_ops::display_path(&default),
                default,
            )
        };
        self.prompt(
            title,
            &description,
            &initial,
            PromptKind::Target {
                sources,
                operation,
                default,
                rename,
            },
        );
    }

    fn menu(&mut self, title: &'static str, list: &[(&str, Action)]) {
        self.screen = Screen::Menu(Menu {
            title,
            options: list
                .iter()
                .map(|&(label, action)| (label.to_owned(), Choice::Action(action)))
                .collect(),
            selected: 0,
        });
    }

    fn choose(&mut self, mut menu: Menu) {
        if menu.options.is_empty() {
            return;
        }
        match menu.options.swap_remove(menu.selected).1 {
            Choice::Action(action) => self.action(action),
            Choice::Drive { panel, path } => self.go(panel, path),
            Choice::Sort(sort) => {
                self.panel_mut().sort = sort;
                self.panel_mut().apply_options();
            }
        }
    }

    fn prompt(&mut self, title: &'static str, description: &str, value: &str, kind: PromptKind) {
        self.screen = Screen::Prompt(Prompt {
            title,
            description: description.to_owned(),
            value: value.to_owned(),
            cursor: value.len(),
            replace: !value.is_empty(),
            kind,
        });
    }

    fn submit(&mut self, prompt: &Prompt) -> io::Result<()> {
        let directory = &self.panel().directory;
        match &prompt.kind {
            PromptKind::Location => {
                let path = if prompt.value == fs_ops::display_path(directory) {
                    directory.clone()
                } else {
                    fs_ops::resolve(directory, &prompt.value)?
                };
                self.panel_mut().go_to(path, None)?;
            }
            PromptKind::Filter => {
                self.panel_mut().filter.clone_from(&prompt.value);
                self.panel_mut().apply_options();
            }
            PromptKind::Mkdir => {
                let path = fs_ops::resolve(directory, &prompt.value)?;
                fs::create_dir(&path)?;
                self.reload();
                if path.parent() == Some(self.panel().directory.as_path()) {
                    self.panel_mut().highlight(path.file_name());
                }
                self.message(format!("Created {}", fs_ops::display_path(&path)));
            }
            PromptKind::NewFile => {
                let path = fs_ops::resolve(directory, &prompt.value)?;
                let editor = Editor::new_file(path)?;
                self.screen = Screen::Editor {
                    editor,
                    discard: false,
                };
            }
            PromptKind::Target {
                sources,
                operation,
                default,
                rename,
            } => {
                let original = if *rename {
                    default
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                } else {
                    fs_ops::display_path(default)
                };
                let target = if prompt.value == original {
                    default.clone()
                } else {
                    fs_ops::resolve(directory, &prompt.value)?
                };
                if *rename && target == *default {
                    return Ok(());
                }
                self.start_job(*operation, sources.clone(), Some(target), *rename)?;
            }
        }
        Ok(())
    }

    fn go(&mut self, index: usize, path: PathBuf) {
        match self.panels[index].go_to(path, None) {
            Ok(()) => self.active = index,
            Err(error) => self.error(error.to_string()),
        }
    }

    fn enter(&mut self) {
        let Some(entry) = self.panel().current() else {
            return;
        };
        match self.panel().current_path() {
            Some(path) if entry.directory => self.go(self.active, path),
            Some(path) => {
                if let Err(error) = platform::open(&path) {
                    self.error(error.to_string());
                }
            }
            None => self.parent(),
        }
    }

    fn parent(&mut self) {
        if let Err(error) = self.panel_mut().up() {
            self.error(error.to_string());
        }
    }

    pub fn reload(&mut self) {
        for index in 0..self.panels.len() {
            if let Err(error) = self.panels[index].reload() {
                self.error(format!(
                    "Could not refresh {}. {error}",
                    fs_ops::display_path(&self.panels[index].directory)
                ));
            }
        }
    }

    fn save(&mut self, editor: &mut Editor) {
        match editor.save() {
            Ok(()) => {
                self.reload();
                self.message("Saved");
            }
            Err(error) => self.error(error.to_string()),
        }
    }

    fn search(&mut self, character: char) {
        let mut query = self
            .search
            .take()
            .filter(|(_, when)| when.elapsed() < Duration::from_millis(900))
            .map(|(query, _)| query)
            .unwrap_or_default();
        query.push(character);
        let mut found = self.panel_mut().find_prefix(&query);
        if !found && query.chars().count() > 1 {
            query.clear();
            query.push(character);
            found = self.panel_mut().find_prefix(&query);
        }
        if found {
            self.message(format!("Find · {query}"));
            self.search = Some((query, Instant::now()));
        } else {
            self.message(format!("No name starts with {query}"));
        }
    }
}

fn open_panel(directory: PathBuf) -> io::Result<Panel> {
    let display = fs_ops::display_path(&directory);
    Panel::new(directory)
        .map_err(|error| io::Error::new(error.kind(), format!("Could not open {display}. {error}")))
}

impl Prompt {
    fn key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('a' | 'A') if key.modifiers == KeyModifiers::CONTROL => {
                self.replace = true
            }
            KeyCode::Home => {
                self.replace = false;
                self.cursor = 0;
            }
            KeyCode::End => {
                self.replace = false;
                self.cursor = self.value.len();
            }
            KeyCode::Left => {
                self.cursor = if self.replace {
                    0
                } else {
                    document::previous(&self.value, self.cursor)
                };
                self.replace = false;
            }
            KeyCode::Right => {
                self.cursor = if self.replace {
                    self.value.len()
                } else {
                    document::next(&self.value, self.cursor)
                };
                self.replace = false;
            }
            KeyCode::Backspace | KeyCode::Delete if self.replace => self.clear(),
            KeyCode::Backspace if self.cursor > 0 => {
                let start = document::previous(&self.value, self.cursor);
                self.value.drain(start..self.cursor);
                self.cursor = start;
            }
            KeyCode::Delete if self.cursor < self.value.len() => {
                self.value.remove(self.cursor);
            }
            KeyCode::Char(character) if document::text_key(key) => {
                if self.replace {
                    self.clear();
                }
                self.value.insert(self.cursor, character);
                self.cursor += character.len_utf8();
            }
            _ => {}
        }
    }

    fn clear(&mut self) {
        self.replace = false;
        self.value.clear();
        self.cursor = 0;
    }
}

pub fn scroll(top: &mut usize, code: KeyCode, page: usize, rows: usize) {
    let end = rows.saturating_sub(page);
    *top = match code {
        KeyCode::Up => top.saturating_sub(1),
        KeyCode::Down => *top + 1,
        KeyCode::PageUp => top.saturating_sub(page),
        KeyCode::PageDown => *top + page,
        KeyCode::Home => 0,
        KeyCode::End => end,
        _ => *top,
    }
    .min(end);
}

pub fn item_count(count: usize) -> String {
    if count == 1 {
        "1 item".into()
    } else {
        format!("{count} items")
    }
}

pub fn delete_description(sources: &[PathBuf]) -> String {
    if let [path] = sources {
        format!("Permanently delete {}?", fs_ops::display_path(path))
    } else {
        format!("Permanently delete {}?", item_count(sources.len()))
    }
}
