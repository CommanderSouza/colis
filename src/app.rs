use std::collections::BTreeSet;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::{Position, Rect};

use crate::packages::{self, Cleanup, Operation, Package, Review, Source};

#[derive(Clone, Copy)]
pub enum Action {
    Source(Source),
    Search,
    Move(isize),
    Scroll(isize),
    Page(isize),
    Edge(bool),
    Row(usize),
    ToggleMark,
    Details,
    Review,
    Proceed,
    Reload,
    Help,
    Back,
    Quit,
}

pub enum Overlay {
    Help,
    Preparing,
    Review(Review),
    Error(String),
}

enum Message {
    List(usize, Source, packages::Result<Vec<Package>>),
    Details(usize, (Source, Package), packages::Result<String>),
    Review(usize, packages::Result<Review>),
    Orphans(usize, packages::Result<Vec<String>>),
}

/// Where the list was before a reload, so it can come back to the same packages.
struct Place {
    source: Source,
    cursor: usize,
    name: Option<String>,
    marked: Vec<String>,
}

#[derive(Default)]
enum Catalog {
    #[default]
    Unloaded,
    Loading,
    Loaded(Vec<Package>),
    Error(String),
}

pub struct App {
    sender: Sender<Message>,
    receiver: Receiver<Message>,
    generation: usize,
    review_id: usize,
    detail_pending: [bool; Source::ALL.len()],
    detail_after: Instant,
    detail_key: Option<(Source, Package)>,
    orphan_summary: String,
    place: Option<Place>,
    catalogs: [Catalog; Source::ALL.len()],
    visible: Vec<usize>,
    marked: BTreeSet<usize>,
    pub source: Source,
    pub filter: String,
    pub searching: bool,
    pub cursor: usize,
    pub offset: usize,
    pub list_height: usize,
    pub details: String,
    pub detail_scroll: u16,
    pub details_only: bool,
    pub details_focused: bool,
    pub overlay: Option<Overlay>,
    pub overlay_scroll: u16,
    pub overlay_height: u16,
    pub notice: Option<(bool, String)>,
    pub hits: Vec<(Rect, Action)>,
    pub details_area: Rect,
    pub operation: Option<Operation>,
    pub quit: bool,
}

impl App {
    pub fn new(source: Source) -> Self {
        let (sender, receiver) = mpsc::channel();
        let mut app = Self {
            sender,
            receiver,
            generation: 0,
            review_id: 0,
            detail_pending: [false; Source::ALL.len()],
            detail_after: Instant::now(),
            detail_key: None,
            orphan_summary: String::new(),
            place: None,
            catalogs: Default::default(),
            visible: Vec::new(),
            marked: BTreeSet::new(),
            source,
            filter: String::new(),
            searching: false,
            cursor: 0,
            offset: 0,
            list_height: 0,
            details: String::new(),
            detail_scroll: 0,
            details_only: false,
            details_focused: false,
            overlay: None,
            overlay_scroll: 0,
            overlay_height: 0,
            notice: None,
            hits: Vec::new(),
            details_area: Rect::default(),
            operation: None,
            quit: false,
        };
        app.load();
        app
    }

    fn load(&mut self) {
        let catalog = &mut self.catalogs[self.source as usize];
        if !matches!(catalog, Catalog::Unloaded) {
            return;
        }
        *catalog = Catalog::Loading;
        let source = self.source;
        let generation = self.generation;
        let sender = self.sender.clone();
        thread::spawn(move || {
            let message = if source == Source::Clean {
                Message::Orphans(generation, packages::orphans())
            } else {
                Message::List(generation, source, packages::list(source))
            };
            let _ = sender.send(message);
        });
    }

    /// Reloads every catalog and comes back to the highlighted package.
    /// Marks survive a manual reload but not a finished transaction.
    pub fn reload(&mut self, keep_marks: bool) {
        let marked = if keep_marks {
            self.marked
                .iter()
                .map(|&index| self.packages()[index].name.clone())
                .collect()
        } else {
            Vec::new()
        };
        self.place = Some(Place {
            source: self.source,
            cursor: self.cursor,
            name: self.current().map(|package| package.name.clone()),
            marked,
        });
        self.generation += 1;
        self.catalogs = Default::default();
        self.marked.clear();
        self.orphan_summary.clear();
        self.refilter();
        if self.source == Source::Clean {
            let cursor = self.place.take().map_or(0, |place| place.cursor);
            self.select(cursor);
        }
        self.invalidate_detail();
        self.load();
    }

    fn restore_place(&mut self) {
        let Some(place) = self.place.take() else {
            return;
        };
        if place.source != self.source {
            return;
        }
        let packages = self.packages();
        let find = |name: &str| {
            packages
                .binary_search_by(|package| package.name.as_str().cmp(name))
                .ok()
        };
        let marked: Vec<usize> = place.marked.iter().filter_map(|name| find(name)).collect();
        let position = place
            .name
            .as_deref()
            .and_then(find)
            .and_then(|index| self.visible.iter().position(|&visible| visible == index));
        self.marked.extend(marked);
        if let Some(position) = position {
            self.select(position);
        }
    }

    pub fn tick(&mut self) {
        while let Ok(message) = self.receiver.try_recv() {
            match message {
                Message::List(generation, source, result) if generation == self.generation => {
                    self.catalogs[source as usize] = match result {
                        Ok(packages) => Catalog::Loaded(packages),
                        Err(error) => Catalog::Error(error),
                    };
                    if source == self.source {
                        self.refilter();
                        self.restore_place();
                    }
                }
                Message::Orphans(generation, result) if generation == self.generation => {
                    self.catalogs[Source::Clean as usize] = Catalog::Loaded(Vec::new());
                    self.orphan_summary = match result {
                        Ok(names) if names.is_empty() => "No orphaned dependencies found.".into(),
                        Ok(names) => format!(
                            "{} orphaned dependencies\n\n{}",
                            names.len(),
                            names.join("\n")
                        ),
                        Err(error) => error,
                    };
                    if self.source == Source::Clean {
                        self.update_cleanup_details();
                    }
                }
                Message::Details(generation, key, result) => {
                    self.detail_pending[key.0 as usize] = false;
                    if generation == self.generation && self.detail_key.as_ref() == Some(&key) {
                        self.details = result
                            .unwrap_or_else(|error| format!("Could not load details\n\n{error}"));
                    }
                }
                Message::Review(id, result) if id == self.review_id => {
                    self.overlay = match result {
                        Ok(review) => Some(Overlay::Review(review)),
                        Err(error) => Some(Overlay::Error(error)),
                    };
                }
                _ => {}
            }
        }

        if self.detail_pending[self.source as usize]
            || self.detail_after > Instant::now()
            || self.source == Source::Clean
        {
            return;
        }
        let Some(package) = self.current().cloned() else {
            return;
        };
        let key = (self.source, package);
        if self.detail_key.as_ref() == Some(&key) {
            return;
        }
        self.detail_key = Some(key.clone());
        self.detail_pending[self.source as usize] = true;
        let sender = self.sender.clone();
        let generation = self.generation;
        thread::spawn(move || {
            let result = packages::details(key.0, &key.1);
            let _ = sender.send(Message::Details(generation, key, result));
        });
    }

    fn switch(&mut self, source: Source) {
        if self.source == source {
            return;
        }
        self.source = source;
        self.place = None;
        self.filter.clear();
        self.searching = false;
        self.details_only = false;
        self.details_focused = false;
        self.marked.clear();
        self.notice = None;
        self.refilter();
        self.load();
    }

    fn refilter(&mut self) {
        self.cursor = 0;
        self.offset = 0;
        let needle = self.filter.trim().to_ascii_lowercase();
        let terms: Vec<_> = needle.split_whitespace().collect();
        if terms.is_empty() {
            self.visible = (0..self.packages().len()).collect();
            self.invalidate_detail();
            return;
        }
        let mut matches: Vec<_> = self
            .packages()
            .iter()
            .enumerate()
            .filter_map(|(index, package)| {
                let name = package.name.to_ascii_lowercase();
                let score = terms.iter().try_fold(0, |score, term| {
                    match_score(&name, term).map(|rank| score + rank)
                })?;
                Some((score, index))
            })
            .collect();
        matches.sort_unstable();
        self.visible = matches.into_iter().map(|(_, index)| index).collect();
        self.invalidate_detail();
    }

    fn invalidate_detail(&mut self) {
        self.detail_key = None;
        self.detail_after = Instant::now() + Duration::from_millis(120);
        self.detail_scroll = 0;
        if self.source == Source::Clean {
            self.update_cleanup_details();
        } else {
            self.details = if self.current().is_some() {
                "Loading package details…"
            } else {
                "Select a package to see its details."
            }
            .into();
        }
    }

    fn update_cleanup_details(&mut self) {
        self.details = match Cleanup::ALL[self.cursor] {
            Cleanup::Orphans if self.orphan_summary.is_empty() => "Checking for orphaned dependencies…".into(),
            Cleanup::Orphans => format!("Dependencies that no installed package requires.\n\n{}", self.orphan_summary),
            Cleanup::Pacman => "Keep two cached versions of installed packages. Drop cached versions of uninstalled packages.\n\nReview shows the dry run before either command is applied.".into(),
            Cleanup::Aur => "Clean paru’s cached build files. Paru opens its own interactive review in the terminal.".into(),
        };
    }

    fn packages(&self) -> &[Package] {
        match &self.catalogs[self.source as usize] {
            Catalog::Loaded(packages) => packages,
            _ => &[],
        }
    }

    pub fn row(&self, position: usize) -> Option<(&Package, bool)> {
        let index = *self.visible.get(position)?;
        Some((&self.packages()[index], self.marked.contains(&index)))
    }

    fn current(&self) -> Option<&Package> {
        self.row(self.cursor).map(|(package, _)| package)
    }

    pub fn len(&self) -> usize {
        if self.source == Source::Clean {
            Cleanup::ALL.len()
        } else {
            self.visible.len()
        }
    }

    pub fn total(&self) -> usize {
        if self.source == Source::Clean {
            Cleanup::ALL.len()
        } else {
            self.packages().len()
        }
    }

    pub fn marked(&self) -> usize {
        self.marked.len()
    }

    pub fn list_status(&self) -> (bool, &str) {
        match &self.catalogs[self.source as usize] {
            Catalog::Error(error) => (true, error),
            Catalog::Loaded(_) if self.filter.is_empty() && self.source == Source::Updates => {
                (false, "The system is up to date.")
            }
            Catalog::Loaded(_) if self.filter.is_empty() => (false, "No packages found."),
            _ if self.source == Source::Updates => (false, "Checking for updates…"),
            Catalog::Loaded(_) => (false, "No matches. Try another filter."),
            _ => (false, "Loading package catalog…"),
        }
    }

    pub fn fit_list(&mut self, height: usize) {
        self.list_height = height;
        if self.cursor < self.offset {
            self.offset = self.cursor;
        } else if height > 0 && self.cursor >= self.offset + height {
            self.offset = self.cursor + 1 - height;
        }
    }

    fn select(&mut self, index: usize) {
        let index = index.min(self.len().saturating_sub(1));
        if index != self.cursor {
            self.cursor = index;
            self.fit_list(self.list_height);
            self.invalidate_detail();
        }
    }

    fn prepare(&mut self) {
        let packages = if self.source == Source::Updates {
            self.packages().to_vec()
        } else if self.marked.is_empty() {
            self.current().cloned().into_iter().collect()
        } else {
            self.marked
                .iter()
                .map(|&index| self.packages()[index].clone())
                .collect::<Vec<_>>()
        };
        if self.source != Source::Clean && packages.is_empty() {
            return;
        }
        let cleanup = if self.source == Source::Clean {
            Cleanup::ALL[self.cursor]
        } else {
            Cleanup::Orphans
        };
        let source = self.source;
        let sender = self.sender.clone();
        self.review_id += 1;
        let id = self.review_id;
        self.overlay = Some(Overlay::Preparing);
        self.overlay_scroll = 0;
        self.notice = None;
        thread::spawn(move || {
            let _ = sender.send(Message::Review(id, Review::new(source, &packages, cleanup)));
        });
    }

    pub fn action(&mut self, action: Action) {
        if self.overlay.is_some() {
            match action {
                Action::Back | Action::Quit => {
                    self.overlay = None;
                    self.review_id += 1;
                }
                Action::Help if matches!(self.overlay, Some(Overlay::Help)) => {
                    self.overlay = None;
                }
                Action::Scroll(delta) | Action::Move(delta) => {
                    self.overlay_scroll = scroll(self.overlay_scroll, delta, 3);
                }
                Action::Page(delta) => {
                    let page = page_size(self.overlay_height);
                    self.overlay_scroll = scroll(self.overlay_scroll, delta, page);
                }
                // Drawing clamps the offset to the last page.
                Action::Edge(end) => self.overlay_scroll = if end { u16::MAX } else { 0 },
                Action::Proceed if matches!(self.overlay, Some(Overlay::Review(_))) => {
                    if let Some(Overlay::Review(review)) = self.overlay.take() {
                        self.operation = Some(review.operation);
                    }
                }
                _ => {}
            }
            return;
        }
        match action {
            Action::Source(source) => self.switch(source),
            Action::Search if self.source != Source::Clean => {
                self.searching = true;
                self.details_focused = false;
            }
            Action::Move(delta) if self.details_only || self.details_focused => {
                self.action(Action::Scroll(delta))
            }
            Action::Move(delta) => self.select(self.cursor.saturating_add_signed(delta)),
            Action::Page(delta) if self.details_only || self.details_focused => {
                // The details block has a border above and below.
                let page = page_size(self.details_area.height.saturating_sub(2));
                self.detail_scroll = scroll(self.detail_scroll, delta, page);
            }
            Action::Page(delta) => {
                let page = self.list_height.saturating_sub(1).max(1) as isize;
                self.select(self.cursor.saturating_add_signed(delta * page));
            }
            Action::Edge(end) if self.details_only || self.details_focused => {
                self.detail_scroll = if end { u16::MAX } else { 0 };
            }
            Action::Edge(end) => self.select(if end { usize::MAX } else { 0 }),
            Action::Scroll(delta) => self.detail_scroll = scroll(self.detail_scroll, delta, 3),
            Action::Row(index) => {
                self.searching = false;
                self.details_focused = false;
                self.select(index);
            }
            Action::ToggleMark if self.source != Source::Updates => {
                if let Some(&index) = self.visible.get(self.cursor) {
                    if !self.marked.insert(index) {
                        self.marked.remove(&index);
                    }
                    self.select(self.cursor + 1);
                }
            }
            Action::Details => {
                self.details_only = !self.details_only;
                self.details_focused = self.details_only;
            }
            Action::Review => {
                self.searching = false;
                self.prepare();
            }
            Action::Reload => self.reload(true),
            Action::Help => {
                self.overlay = Some(Overlay::Help);
                self.overlay_scroll = 0;
            }
            Action::Back if self.searching => self.searching = false,
            Action::Back if self.details_only || self.details_focused => {
                self.details_only = false;
                self.details_focused = false;
            }
            Action::Back if !self.filter.is_empty() => {
                self.filter.clear();
                self.refilter();
            }
            Action::Back if !self.marked.is_empty() => self.marked.clear(),
            Action::Quit => self.quit = true,
            _ => {}
        }
    }

    pub fn key(&mut self, key: KeyEvent) {
        use KeyCode::*;
        let action = match (key.code, key.modifiers) {
            (Char('c' | 'q'), KeyModifiers::CONTROL) => Action::Quit,
            (Char('r'), KeyModifiers::ALT) => Action::Source(Source::Repo),
            (Char('a'), KeyModifiers::ALT) => Action::Source(Source::Aur),
            (Char('i'), KeyModifiers::ALT) => Action::Source(Source::Installed),
            (Char('c'), KeyModifiers::ALT) => Action::Source(Source::Clean),
            (Char('g'), KeyModifiers::ALT) => Action::Source(Source::Updates),
            (Char('p'), KeyModifiers::ALT) => Action::Details,
            (Char('j'), KeyModifiers::ALT) => Action::Scroll(1),
            (Char('k'), KeyModifiers::ALT) => Action::Scroll(-1),
            (Char('d'), KeyModifiers::ALT) => Action::Scroll(4),
            (Char('u'), KeyModifiers::ALT) => Action::Scroll(-4),
            (Esc, _) => Action::Back,
            (F(1), _) => Action::Help,
            (F(5), _) => Action::Reload,
            (Up, _) => Action::Move(-1),
            (Down, _) => Action::Move(1),
            (PageUp, _) => Action::Page(-1),
            (PageDown, _) => Action::Page(1),
            (Home, _) if !self.searching => Action::Edge(false),
            (End, _) if !self.searching => Action::Edge(true),
            (Enter, _) if self.overlay.is_some() => return,
            (Char('y' | 'Y'), _) if self.overlay.is_some() => Action::Proceed,
            (Char('n' | 'N' | 'q'), _) if self.overlay.is_some() => Action::Back,
            (Char('?'), _) if self.overlay.is_some() => Action::Help,
            _ if self.overlay.is_some() => return,
            (Enter, _) if self.searching => {
                self.searching = false;
                return;
            }
            (Enter, _) => Action::Review,
            (Tab, _) => Action::ToggleMark,
            (Backspace, _) if self.searching => {
                self.filter.pop();
                self.refilter();
                return;
            }
            (Char('u'), KeyModifiers::CONTROL) if self.searching => {
                self.filter.clear();
                self.refilter();
                return;
            }
            (Char(character), modifiers)
                if self.searching && (modifiers.is_empty() || modifiers == KeyModifiers::SHIFT) =>
            {
                self.filter.push(character);
                self.refilter();
                return;
            }
            (Char('/'), _) => Action::Search,
            (Char('?'), _) => Action::Help,
            (Char('q'), _) => Action::Quit,
            (Char(c @ '1'..='5'), _) => Action::Source(Source::ALL[c as usize - '1' as usize]),
            _ => return,
        };
        self.action(action);
    }

    pub fn mouse(&mut self, event: MouseEvent) {
        let pos = Position::new(event.column, event.row);
        match event.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                if let Some((_, action)) = self.hits.iter().find(|(rect, _)| rect.contains(pos)) {
                    self.action(*action);
                } else if self.overlay.is_none() && self.details_area.contains(pos) {
                    self.details_focused = true;
                    self.searching = false;
                }
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let delta = if event.kind == MouseEventKind::ScrollUp {
                    -1
                } else {
                    1
                };
                if self.overlay.is_some() || self.details_area.contains(pos) {
                    self.action(Action::Scroll(delta));
                } else if self
                    .hits
                    .iter()
                    .any(|(rect, action)| matches!(action, Action::Row(_)) && rect.contains(pos))
                {
                    self.select(self.cursor.saturating_add_signed(delta * 3));
                }
            }
            _ => {}
        }
    }
}

fn page_size(height: u16) -> isize {
    height.saturating_sub(1).max(1) as isize
}

fn scroll(current: u16, delta: isize, multiplier: isize) -> u16 {
    (current as isize + delta * multiplier).clamp(0, u16::MAX as isize) as u16
}

fn match_score(name: &str, term: &str) -> Option<usize> {
    if let Some(offset) = name.find(term) {
        return Some(offset);
    }
    let mut remaining = name.bytes();
    term.bytes()
        .all(|byte| remaining.any(|candidate| candidate == byte))
        .then_some(100 + name.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loaded(source: Source) -> App {
        let mut app = App::new(source);
        app.list_height = 10;
        wait(&mut app);
        app
    }

    fn wait(app: &mut App) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !matches!(app.catalogs[app.source as usize], Catalog::Loaded(_)) {
            assert!(Instant::now() < deadline, "catalog did not load");
            app.tick();
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn names(app: &App) -> Vec<String> {
        app.marked
            .iter()
            .map(|&index| app.packages()[index].name.clone())
            .collect()
    }

    #[test]
    fn manual_reload_keeps_the_highlighted_package_and_marks() {
        let mut app = loaded(Source::Repo);
        app.action(Action::Move(5));
        app.action(Action::ToggleMark);
        app.action(Action::ToggleMark);
        let current = app.current().unwrap().name.clone();
        app.action(Action::Reload);
        wait(&mut app);
        assert_eq!(app.current().unwrap().name, current);
        assert_eq!(current, "hyperfine");
        assert_eq!(names(&app), ["git-delta", "glow"]);
    }

    #[test]
    fn reload_after_a_transaction_clears_marks_but_keeps_the_place() {
        let mut app = loaded(Source::Repo);
        app.action(Action::Move(3));
        app.action(Action::ToggleMark);
        app.reload(false);
        wait(&mut app);
        assert_eq!(app.current().unwrap().name, "fzf");
        assert!(app.marked.is_empty());
    }

    fn press(app: &mut App, code: KeyCode) {
        app.key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    #[test]
    fn page_keys_move_one_page_in_the_list_and_the_details() {
        let mut app = loaded(Source::Repo);
        press(&mut app, KeyCode::PageDown);
        assert_eq!(app.cursor, 9);
        press(&mut app, KeyCode::End);
        assert_eq!(app.cursor, app.len() - 1);
        press(&mut app, KeyCode::Home);
        assert_eq!(app.cursor, 0);

        app.details_focused = true;
        app.details_area = Rect::new(0, 0, 40, 12);
        press(&mut app, KeyCode::PageDown);
        assert_eq!(app.detail_scroll, 9);
        press(&mut app, KeyCode::Down);
        assert_eq!(app.detail_scroll, 12);
        press(&mut app, KeyCode::PageUp);
        assert_eq!(app.detail_scroll, 3);
        assert_eq!(app.cursor, 0);
    }

    #[test]
    fn help_key_toggles_and_q_closes_windows() {
        let mut app = loaded(Source::Repo);
        press(&mut app, KeyCode::Char('?'));
        assert!(matches!(app.overlay, Some(Overlay::Help)));
        press(&mut app, KeyCode::Char('?'));
        assert!(app.overlay.is_none());
        press(&mut app, KeyCode::F(1));
        press(&mut app, KeyCode::Char('q'));
        assert!(app.overlay.is_none());
        assert!(!app.quit);
    }

    #[test]
    fn escape_never_quits_but_q_does() {
        let mut app = loaded(Source::Repo);
        press(&mut app, KeyCode::Char('/'));
        press(&mut app, KeyCode::Char('z'));
        press(&mut app, KeyCode::Esc);
        assert!(!app.searching);
        press(&mut app, KeyCode::Esc);
        assert!(app.filter.is_empty());
        press(&mut app, KeyCode::Esc);
        press(&mut app, KeyCode::Esc);
        assert!(!app.quit);
        press(&mut app, KeyCode::Char('q'));
        assert!(app.quit);
    }

    #[test]
    fn updates_view_lists_updates_and_reviews_a_system_upgrade() {
        let mut app = loaded(Source::Repo);
        press(&mut app, KeyCode::Char('5'));
        assert_eq!(app.source, Source::Updates);
        wait(&mut app);
        assert_eq!(app.len(), 3);
        assert_eq!(app.current().unwrap().name, "fzf");
        // Marking does not apply to a system upgrade.
        press(&mut app, KeyCode::Tab);
        assert_eq!(app.marked(), 0);
        press(&mut app, KeyCode::Enter);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !matches!(app.overlay, Some(Overlay::Review(_))) {
            assert!(Instant::now() < deadline, "review did not open");
            app.tick();
            thread::sleep(Duration::from_millis(10));
        }
        let Some(Overlay::Review(review)) = &app.overlay else {
            unreachable!()
        };
        assert!(review.summary.starts_with("Upgrade 3 packages"));
        assert!(review.summary.contains("yay-bin  12.5.0-1 → 12.5.1-1  aur"));
        press(&mut app, KeyCode::Char('y'));
        assert!(matches!(app.operation, Some(Operation::Upgrade { .. })));
        press(&mut app, KeyCode::Char('4'));
        app.key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::ALT));
        assert_eq!(app.source, Source::Updates);
    }

    #[test]
    fn ctrl_u_clears_the_filter_while_typing() {
        let mut app = loaded(Source::Repo);
        press(&mut app, KeyCode::Char('/'));
        for character in "zo".chars() {
            press(&mut app, KeyCode::Char(character));
        }
        assert_eq!(app.len(), 1);
        app.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        assert!(app.filter.is_empty());
        assert!(app.searching);
        assert_eq!(app.len(), app.total());
    }
}
