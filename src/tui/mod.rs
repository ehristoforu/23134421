mod actions;
mod logo;
mod settings;
mod ui;

use crate::analyze::{self, Analysis};
use crate::cli::TuiArgs;
use crate::config::Config;
use crate::history::FrozenStore;
use crate::model::{ProcInfo, Snapshot};
use crate::runtime::{self, Event as RuntimeEvent, ModeDef, RuntimeState};
use crate::sys;
use anyhow::Result;
use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use crossterm::execute;
use ratatui::layout::Rect;
use ratatui::widgets::{ListState, TableState};
use std::collections::{HashSet, VecDeque};
use std::io;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use actions::Action;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Dashboard,
    Processes,
    Modes,
    Logs,
    Settings,
    Help,
}

impl Page {
    pub const ALL: [Page; 6] = [
        Page::Dashboard,
        Page::Processes,
        Page::Modes,
        Page::Logs,
        Page::Settings,
        Page::Help,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Page::Dashboard => "Dashboard",
            Page::Processes => "Processes",
            Page::Modes => "Modes",
            Page::Logs => "Logs",
            Page::Settings => "Settings",
            Page::Help => "Help",
        }
    }

    fn index(self) -> usize {
        match self {
            Page::Dashboard => 0,
            Page::Processes => 1,
            Page::Modes => 2,
            Page::Logs => 3,
            Page::Settings => 4,
            Page::Help => 5,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ModeEditor {
    name: String,
    auto: bool,
    sensitivity: f64,
    ram_warn: f64,
    ram_kill: f64,
    psi_warn: f64,
    psi_kill: f64,
    focus: usize,
}

impl ModeEditor {
    const FIELDS: [&'static str; 6] = [
        "NAME", "AUTO", "RAM WARN", "RAM KILL", "PSI WARN", "PSI KILL",
    ];

    fn from_mode(mode: &ModeDef) -> Self {
        Self {
            name: format!("custom-{}", (crate::policy::now_ms() / 1000) % 100_000),
            auto: false,
            sensitivity: mode.sensitivity.clamp(0.5, 2.0),
            ram_warn: mode.ram_warn,
            ram_kill: mode.ram_kill,
            psi_warn: mode.psi_warn,
            psi_kill: mode.psi_kill,
            focus: 0,
        }
    }

    fn adjust(&mut self, direction: f64) {
        match self.focus {
            1 => self.auto = !self.auto,
            2 => self.ram_warn = (self.ram_warn + direction).clamp(1.0, 90.0),
            3 => self.ram_kill = (self.ram_kill + direction).clamp(0.0, 80.0),
            4 => self.psi_warn = (self.psi_warn + direction).clamp(1.0, 95.0),
            5 => self.psi_kill = (self.psi_kill + direction).clamp(1.0, 100.0),
            _ => {}
        }
    }

    fn to_mode(&self) -> ModeDef {
        ModeDef {
            name: self.name.clone(),
            label: self.name.clone(),
            auto: self.auto,
            sensitivity: self.sensitivity,
            ram_warn: self.ram_warn,
            ram_kill: self.ram_kill,
            psi_warn: self.psi_warn,
            psi_kill: self.psi_kill,
            custom: true,
            note: "custom mode".to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortMode {
    Rss,
    Cpu,
    Oom,
    Name,
}

impl SortMode {
    pub fn label(self) -> &'static str {
        match self {
            SortMode::Rss => "rss",
            SortMode::Cpu => "cpu",
            SortMode::Oom => "oom",
            SortMode::Name => "name",
        }
    }

    fn next(self) -> Self {
        match self {
            SortMode::Rss => SortMode::Cpu,
            SortMode::Cpu => SortMode::Oom,
            SortMode::Oom => SortMode::Name,
            SortMode::Name => SortMode::Rss,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DashboardItem {
    Refresh,
    Trim,
    Clean,
    ThawAll,
    Compression,
    Processes,
    Settings,
    Quit,
}

pub const DASHBOARD_ITEMS: [(DashboardItem, &str); 8] = [
    (DashboardItem::Refresh, "Refresh now"),
    (DashboardItem::Trim, "Trim idle apps"),
    (DashboardItem::Clean, "Clean memory caches"),
    (DashboardItem::ThawAll, "Thaw all frozen"),
    (DashboardItem::Compression, "Toggle compression"),
    (DashboardItem::Processes, "Open processes"),
    (DashboardItem::Settings, "Open settings"),
    (DashboardItem::Quit, "Close dashboard (tray stays)"),
];

struct Confirm {
    title: String,
    body: String,
    action: Action,
}

pub struct App {
    cfg: Config,
    config_path: Option<PathBuf>,
    system: bool,
    snapshot: Option<Snapshot>,
    processes: Vec<ProcInfo>,
    frozen_pids: HashSet<u32>,
    table_state: TableState,
    actions_state: ListState,
    settings_state: ListState,
    modes_state: ListState,
    page: Page,
    sort: SortMode,
    interval: Duration,
    last_refresh: Instant,
    message: String,
    message_ok: bool,
    message_until: Option<Instant>,
    running: Option<(String, Receiver<actions::Outcome>)>,
    confirm: Option<Confirm>,
    logo: image::RgbaImage,
    tab_rects: Vec<(Rect, Page)>,
    action_rects: Vec<(Rect, usize)>,
    table_rect: Rect,
    settings_rect: Rect,
    modes_rect: Rect,
    confirm_yes: Rect,
    confirm_no: Rect,
    settings_dirty: bool,
    modes: Vec<ModeDef>,
    active_mode: ModeDef,
    runtime_state: Option<RuntimeState>,
    local_analysis: Option<Analysis>,
    logs: Vec<RuntimeEvent>,
    log_scroll: usize,
    ram_history: VecDeque<u64>,
    psi_history: VecDeque<u64>,
    editor: Option<ModeEditor>,
    quit: bool,
}

impl App {
    fn new(
        cfg: Config,
        config_path: Option<PathBuf>,
        system: bool,
        interval: Duration,
        logo: image::RgbaImage,
    ) -> Self {
        let mut table_state = TableState::default();
        table_state.select(Some(0));
        let mut actions_state = ListState::default();
        actions_state.select(Some(0));
        let mut settings_state = ListState::default();
        settings_state.select(Some(0));
        let mut modes_state = ListState::default();
        modes_state.select(Some(0));
        let modes = display_modes(&cfg);
        let active_mode = runtime::active_mode(&cfg);
        Self {
            cfg,
            config_path,
            system,
            snapshot: None,
            processes: Vec::new(),
            frozen_pids: HashSet::new(),
            table_state,
            actions_state,
            settings_state,
            modes_state,
            page: Page::Dashboard,
            sort: SortMode::Rss,
            interval,
            last_refresh: Instant::now(),
            message: String::new(),
            message_ok: true,
            message_until: None,
            running: None,
            confirm: None,
            logo,
            tab_rects: Vec::new(),
            action_rects: Vec::new(),
            table_rect: Rect::default(),
            settings_rect: Rect::default(),
            modes_rect: Rect::default(),
            confirm_yes: Rect::default(),
            confirm_no: Rect::default(),
            settings_dirty: false,
            modes,
            active_mode,
            runtime_state: None,
            local_analysis: None,
            logs: Vec::new(),
            log_scroll: 0,
            ram_history: VecDeque::new(),
            psi_history: VecDeque::new(),
            editor: None,
            quit: false,
        }
    }

    fn run_loop(&mut self, terminal: &mut ratatui::DefaultTerminal) -> Result<()> {
        while !self.quit {
            if event::poll(Duration::from_millis(100))? {
                self.on_event(event::read()?);
            }
            self.poll_action();
            if self.last_refresh.elapsed() >= self.interval {
                self.refresh();
            }
            terminal.draw(|frame| ui::draw(frame, self))?;
        }
        Ok(())
    }

    fn on_event(&mut self, event: Event) {
        match event {
            Event::Key(key) => self.on_key(key),
            Event::Mouse(mouse) => self.on_mouse(mouse),
            _ => {}
        }
    }

    fn on_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        if self.confirm.is_some() {
            match key.code {
                KeyCode::Enter | KeyCode::Char('y') | KeyCode::Char('Y') => self.apply_confirm(),
                KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => self.confirm = None,
                _ => {}
            }
            return;
        }
        if self.editor.is_some() {
            self.on_editor_key(key);
            return;
        }
        match key.code {
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.quit = true;
                return;
            }
            KeyCode::Char('q') | KeyCode::Char('Q') => {
                if self.running.is_some() {
                    self.set_message("an action is still running", false);
                } else {
                    self.quit = true;
                }
                return;
            }
            KeyCode::Tab => {
                self.next_page(1);
                return;
            }
            KeyCode::BackTab => {
                self.next_page(-1);
                return;
            }
            KeyCode::Char('1') => {
                self.page = Page::Dashboard;
                return;
            }
            KeyCode::Char('2') => {
                self.page = Page::Processes;
                return;
            }
            KeyCode::Char('3') => {
                self.page = Page::Modes;
                return;
            }
            KeyCode::Char('4') => {
                self.page = Page::Logs;
                return;
            }
            KeyCode::Char('5') => {
                self.page = Page::Settings;
                return;
            }
            KeyCode::Char('6') | KeyCode::Char('?') => {
                self.page = Page::Help;
                return;
            }
            KeyCode::Char('r') | KeyCode::F(5) => {
                self.refresh();
                self.set_message("refreshed", true);
                return;
            }
            KeyCode::Esc => {
                if self.page == Page::Dashboard {
                    if self.running.is_none() {
                        self.quit = true;
                    }
                } else {
                    self.page = Page::Dashboard;
                }
                return;
            }
            _ => {}
        }
        match self.page {
            Page::Dashboard => self.on_dashboard_key(key.code),
            Page::Processes => self.on_process_key(key.code),
            Page::Modes => self.on_modes_key(key.code),
            Page::Logs => self.on_logs_key(key.code),
            Page::Settings => self.on_settings_key(key.code),
            Page::Help => {}
        }
    }

    fn on_editor_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                self.editor = None;
                return;
            }
            KeyCode::Enter => {
                self.save_editor();
                return;
            }
            _ => {}
        }
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        match key.code {
            KeyCode::Tab | KeyCode::Down => {
                editor.focus = (editor.focus + 1) % ModeEditor::FIELDS.len()
            }
            KeyCode::BackTab | KeyCode::Up => {
                editor.focus =
                    (editor.focus + ModeEditor::FIELDS.len() - 1) % ModeEditor::FIELDS.len()
            }
            KeyCode::Left | KeyCode::Char('-') => editor.adjust(-1.0),
            KeyCode::Right | KeyCode::Char('+') | KeyCode::Char('=') => editor.adjust(1.0),
            KeyCode::Char('a') | KeyCode::Char('A') => editor.auto = !editor.auto,
            KeyCode::Backspace => {
                if editor.focus == 0 {
                    editor.name.pop();
                }
            }
            KeyCode::Char(c) => {
                if editor.focus == 0
                    && (c.is_ascii_alphanumeric() || c == '-' || c == '_')
                    && editor.name.len() < 32
                {
                    editor.name.push(c);
                }
            }
            _ => {}
        }
    }

    fn on_modes_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Up | KeyCode::Char('k') => self.move_modes(-1),
            KeyCode::Down | KeyCode::Char('j') => self.move_modes(1),
            KeyCode::Enter | KeyCode::Char(' ') => self.activate_selected_mode(),
            KeyCode::Char('o') | KeyCode::Char('O') => self.set_mode("off"),
            KeyCode::Char('n') | KeyCode::Char('N') => {
                self.editor = Some(ModeEditor::from_mode(&self.active_mode));
            }
            KeyCode::Char('d') | KeyCode::Char('D') => self.delete_selected_mode(),
            _ => {}
        }
    }

    fn on_logs_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Up | KeyCode::Char('k') => self.log_scroll = self.log_scroll.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => {
                let max = self.logs.len().saturating_sub(1);
                self.log_scroll = (self.log_scroll + 1).min(max);
            }
            KeyCode::PageUp => self.log_scroll = self.log_scroll.saturating_sub(10),
            KeyCode::PageDown => {
                let max = self.logs.len().saturating_sub(1);
                self.log_scroll = (self.log_scroll + 10).min(max);
            }
            KeyCode::Home | KeyCode::Char('g') => self.log_scroll = 0,
            KeyCode::End | KeyCode::Char('G') => {
                self.log_scroll = self.logs.len().saturating_sub(1)
            }
            KeyCode::Char('l') | KeyCode::Char('L') => {
                self.logs = runtime::read_events(&self.cfg, 200);
                self.set_message("logs refreshed", true);
            }
            _ => {}
        }
    }

    fn on_dashboard_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Up | KeyCode::Char('k') => self.move_actions(-1),
            KeyCode::Down | KeyCode::Char('j') => self.move_actions(1),
            KeyCode::Enter | KeyCode::Char(' ') => {
                let index = self.actions_state.selected().unwrap_or(0);
                self.execute_dashboard(DASHBOARD_ITEMS[index].0);
            }
            KeyCode::Char('t') => self.request_action(Action::TrimIdle),
            KeyCode::Char('c') => self.request_action(Action::Clean),
            KeyCode::Char('a') => self.request_action(Action::ThawAll),
            KeyCode::Char('e') => self.toggle_compression(),
            _ => {}
        }
    }

    fn on_process_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Up | KeyCode::Char('k') => self.move_process(-1),
            KeyCode::Down | KeyCode::Char('j') => self.move_process(1),
            KeyCode::PageUp => self.move_process(-10),
            KeyCode::PageDown => self.move_process(10),
            KeyCode::Home => self.select_process(0),
            KeyCode::End => {
                let last = self.processes.len().saturating_sub(1);
                self.select_process(last);
            }
            KeyCode::Char('f') => {
                if let Some(proc) = self.selected_process().cloned() {
                    self.request_action(Action::Freeze(proc));
                }
            }
            KeyCode::Char('t') => {
                if let Some(proc) = self.selected_process().cloned() {
                    self.request_action(Action::Thaw(proc));
                }
            }
            KeyCode::Char('x') => {
                if let Some(proc) = self.selected_process().cloned() {
                    self.request_action(Action::Kill(proc));
                }
            }
            KeyCode::Char('a') => self.request_action(Action::ThawAll),
            KeyCode::Char('s') => {
                self.sort = self.sort.next();
                self.refresh();
                self.set_message(format!("sorted by {}", self.sort.label()), true);
            }
            _ => {}
        }
    }

    fn on_settings_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Up | KeyCode::Char('k') => self.move_settings(-1),
            KeyCode::Down | KeyCode::Char('j') => self.move_settings(1),
            KeyCode::Left | KeyCode::Char('-') => self.adjust_setting(-1),
            KeyCode::Right | KeyCode::Char('+') | KeyCode::Char('=') => self.adjust_setting(1),
            KeyCode::Enter | KeyCode::Char(' ') => self.toggle_setting(),
            KeyCode::Char('s') => self.save_settings(),
            KeyCode::Char('l') => self.reload_settings(),
            _ => {}
        }
    }

    fn on_mouse(&mut self, mouse: MouseEvent) {
        if self.editor.is_some() {
            return;
        }
        if self.confirm.is_some() {
            if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
                if self.confirm_yes.contains((mouse.column, mouse.row).into()) {
                    self.apply_confirm();
                } else if self.confirm_no.contains((mouse.column, mouse.row).into()) {
                    self.confirm = None;
                }
            }
            return;
        }
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => self.on_click(mouse.column, mouse.row),
            MouseEventKind::ScrollDown => self.scroll_selection(1),
            MouseEventKind::ScrollUp => self.scroll_selection(-1),
            _ => {}
        }
    }

    fn on_click(&mut self, x: u16, y: u16) {
        if let Some(page) = self
            .tab_rects
            .iter()
            .find(|(rect, _)| rect.contains((x, y).into()))
            .map(|(_, page)| *page)
        {
            self.page = page;
            return;
        }
        match self.page {
            Page::Dashboard => {
                let clicked = self
                    .action_rects
                    .iter()
                    .find(|(rect, _)| rect.contains((x, y).into()))
                    .map(|(_, index)| *index);
                if let Some(index) = clicked {
                    self.actions_state.select(Some(index));
                    self.execute_dashboard(DASHBOARD_ITEMS[index].0);
                    return;
                }
            }
            Page::Processes => {
                if self.table_rect.contains((x, y).into()) && y > self.table_rect.y {
                    let row = (y - self.table_rect.y - 1) as usize + self.table_state.offset();
                    if row < self.processes.len() {
                        self.table_state.select(Some(row));
                    }
                }
            }
            Page::Modes => {
                if self.modes_rect.contains((x, y).into()) {
                    let row = (y - self.modes_rect.y) as usize + self.modes_state.offset();
                    if row < self.modes.len() {
                        self.modes_state.select(Some(row));
                        self.activate_selected_mode();
                    }
                }
            }
            Page::Settings => {
                if self.settings_rect.contains((x, y).into()) {
                    let row = (y - self.settings_rect.y) as usize + self.settings_state.offset();
                    if row < settings::ALL.len() {
                        self.settings_state.select(Some(row));
                    }
                }
            }
            Page::Logs | Page::Help => {}
        }
    }

    fn scroll_selection(&mut self, delta: isize) {
        match self.page {
            Page::Dashboard => self.move_actions(delta),
            Page::Processes => self.move_process(delta),
            Page::Modes => self.move_modes(delta),
            Page::Settings => self.move_settings(delta),
            Page::Logs | Page::Help => {}
        }
    }

    fn next_page(&mut self, delta: isize) {
        let next = (self.page.index() as isize + delta).rem_euclid(Page::ALL.len() as isize);
        self.page = Page::ALL[next as usize];
    }

    fn move_actions(&mut self, delta: isize) {
        let current = self.actions_state.selected().unwrap_or(0) as isize;
        let next = (current + delta).clamp(0, DASHBOARD_ITEMS.len() as isize - 1);
        self.actions_state.select(Some(next as usize));
    }

    fn move_modes(&mut self, delta: isize) {
        if self.modes.is_empty() {
            self.modes_state.select(None);
            return;
        }
        let current = self.modes_state.selected().unwrap_or(0) as isize;
        let next = (current + delta).clamp(0, self.modes.len() as isize - 1);
        self.modes_state.select(Some(next as usize));
    }

    fn activate_selected_mode(&mut self) {
        let Some(mode) = self
            .modes_state
            .selected()
            .and_then(|index| self.modes.get(index))
            .cloned()
        else {
            return;
        };
        self.set_mode(&mode.name);
    }

    fn set_mode(&mut self, name: &str) {
        match runtime::set_mode(&self.cfg, name) {
            Ok(()) => {
                self.active_mode = runtime::active_mode(&self.cfg);
                self.modes = display_modes(&self.cfg);
                let label = self.active_mode.label.clone();
                self.set_message(format!("mode: {label}"), true);
            }
            Err(error) => self.set_message(format!("mode switch failed: {error}"), false),
        }
    }

    fn save_editor(&mut self) {
        let Some(editor) = self.editor.clone() else {
            return;
        };
        let mode = editor.to_mode();
        match runtime::save_custom_mode(&self.cfg, mode) {
            Ok(saved) => {
                self.modes = display_modes(&self.cfg);
                self.editor = None;
                if let Some(index) = self.modes.iter().position(|mode| mode.name == saved.name) {
                    self.modes_state.select(Some(index));
                }
                self.set_mode(&saved.name);
            }
            Err(error) => self.set_message(format!("custom mode invalid: {error}"), false),
        }
    }

    fn delete_selected_mode(&mut self) {
        let Some(mode) = self
            .modes_state
            .selected()
            .and_then(|index| self.modes.get(index))
            .cloned()
        else {
            return;
        };
        if !mode.custom {
            self.set_message("built-in modes cannot be deleted", false);
            return;
        }
        match runtime::delete_custom_mode(&self.cfg, &mode.name) {
            Ok(()) => {
                if self.active_mode.name == mode.name {
                    self.set_mode("manual");
                }
                self.modes = display_modes(&self.cfg);
                self.modes_state.select(Some(0));
                self.set_message(format!("deleted mode {}", mode.name), true);
            }
            Err(error) => self.set_message(format!("delete failed: {error}"), false),
        }
    }

    fn move_settings(&mut self, delta: isize) {
        let current = self.settings_state.selected().unwrap_or(0) as isize;
        let next = (current + delta).clamp(0, settings::ALL.len() as isize - 1);
        self.settings_state.select(Some(next as usize));
    }

    fn move_process(&mut self, delta: isize) {
        if self.processes.is_empty() {
            self.table_state.select(None);
            return;
        }
        let current = self.table_state.selected().unwrap_or(0) as isize;
        let next = (current + delta).clamp(0, self.processes.len() as isize - 1);
        self.table_state.select(Some(next as usize));
    }

    fn select_process(&mut self, index: usize) {
        if index < self.processes.len() {
            self.table_state.select(Some(index));
        }
    }

    fn selected_process(&self) -> Option<&ProcInfo> {
        let index = self.table_state.selected()?;
        self.processes.get(index)
    }

    fn execute_dashboard(&mut self, item: DashboardItem) {
        match item {
            DashboardItem::Refresh => {
                self.refresh();
                self.set_message("refreshed", true);
            }
            DashboardItem::Trim => self.request_action(Action::TrimIdle),
            DashboardItem::Clean => self.request_action(Action::Clean),
            DashboardItem::ThawAll => self.request_action(Action::ThawAll),
            DashboardItem::Compression => self.toggle_compression(),
            DashboardItem::Processes => self.page = Page::Processes,
            DashboardItem::Settings => self.page = Page::Settings,
            DashboardItem::Quit => self.quit = true,
        }
    }

    fn toggle_compression(&mut self) {
        let enabled = self
            .snapshot
            .as_ref()
            .map(|snapshot| snapshot.compression.enabled)
            .unwrap_or(false);
        if enabled {
            self.request_action(Action::DisableCompression);
        } else {
            self.request_action(Action::EnableCompression);
        }
    }

    fn request_action(&mut self, action: Action) {
        if self.running.is_some() {
            self.set_message("another action is still running", false);
            return;
        }
        if let Some((title, body)) = action.confirm() {
            self.confirm = Some(Confirm {
                title,
                body,
                action,
            });
            return;
        }
        self.start_action(action);
    }

    fn apply_confirm(&mut self) {
        if let Some(confirm) = self.confirm.take() {
            self.start_action(confirm.action);
        }
    }

    fn start_action(&mut self, action: Action) {
        if self.running.is_some() {
            self.set_message("another action is still running", false);
            return;
        }
        let label = action.label();
        let cfg = self.cfg.clone();
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let outcome = actions::perform(cfg, action);
            let _ = sender.send(outcome);
        });
        self.running = Some((label, receiver));
    }

    fn poll_action(&mut self) {
        let received = match &self.running {
            Some((_, receiver)) => Some(receiver.try_recv()),
            None => None,
        };
        match received {
            Some(Ok(outcome)) => {
                self.running = None;
                self.set_message(outcome.message, outcome.ok);
                self.refresh();
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.running = None;
                self.set_message("action worker stopped unexpectedly", false);
            }
            _ => {}
        }
    }

    fn adjust_setting(&mut self, direction: i32) {
        let index = self.settings_state.selected().unwrap_or(0);
        if let Some(id) = settings::ALL.get(index) {
            settings::adjust(&mut self.cfg, *id, direction);
            if *id == settings::SettingId::Interval {
                self.interval = Duration::from_millis(self.cfg.general.interval_ms);
            }
            self.settings_dirty = true;
        }
    }

    fn toggle_setting(&mut self) {
        let index = self.settings_state.selected().unwrap_or(0);
        if let Some(id) = settings::ALL.get(index) {
            settings::toggle(&mut self.cfg, *id);
            self.settings_dirty = true;
        }
    }

    fn save_settings(&mut self) {
        match self.cfg.validate() {
            Ok(()) => match self.cfg.save(self.config_path.clone(), self.system) {
                Ok(()) => {
                    self.settings_dirty = false;
                    self.interval = Duration::from_millis(self.cfg.general.interval_ms);
                    self.set_message("settings saved", true);
                }
                Err(error) => self.set_message(format!("save failed: {error}"), false),
            },
            Err(error) => self.set_message(format!("invalid settings: {error}"), false),
        }
    }

    fn reload_settings(&mut self) {
        match Config::load(self.config_path.clone(), self.system) {
            Ok(cfg) => {
                self.cfg = cfg;
                self.interval = Duration::from_millis(self.cfg.general.interval_ms);
                self.settings_dirty = false;
                self.set_message("settings reloaded", true);
            }
            Err(error) => self.set_message(format!("reload failed: {error}"), false),
        }
    }

    fn refresh(&mut self) {
        let selected_mode = self
            .modes_state
            .selected()
            .and_then(|index| self.modes.get(index))
            .map(|mode| mode.name.clone());
        self.active_mode = runtime::active_mode(&self.cfg);
        self.modes = display_modes(&self.cfg);
        if let Some(name) = selected_mode {
            if let Some(index) = self.modes.iter().position(|mode| mode.name == name) {
                self.modes_state.select(Some(index));
            }
        }
        self.runtime_state = runtime::read_state(&self.cfg);
        self.logs = runtime::read_events(&self.cfg, 200);

        let snapshot = sys::snapshot(&self.cfg);
        let processes = sys::processes();
        match (snapshot, processes) {
            (Ok(snapshot), Ok(mut processes)) => {
                let selected_pid = self.selected_process().map(|proc| proc.pid);
                sort_processes(&mut processes, self.sort);
                let selected = selected_pid
                    .and_then(|pid| processes.iter().position(|proc| proc.pid == pid))
                    .unwrap_or(0);
                self.local_analysis = Some(analyze::analyze(
                    &self.cfg,
                    &self.active_mode,
                    &snapshot,
                    &processes,
                ));
                self.ram_history
                    .push_back(snapshot.ram.used_percent().round().clamp(0.0, 100.0) as u64);
                self.psi_history.push_back(
                    snapshot
                        .psi
                        .map(|psi| psi.some_avg10.round().clamp(0.0, 100.0) as u64)
                        .unwrap_or(0),
                );
                while self.ram_history.len() > 120 {
                    self.ram_history.pop_front();
                }
                while self.psi_history.len() > 120 {
                    self.psi_history.pop_front();
                }
                self.processes = processes;
                if self.processes.is_empty() {
                    self.table_state.select(None);
                } else {
                    self.table_state
                        .select(Some(selected.min(self.processes.len() - 1)));
                }
                self.frozen_pids = FrozenStore::load(&self.cfg)
                    .map(|store| {
                        store
                            .entries()
                            .iter()
                            .filter_map(|entry| entry.pid)
                            .collect()
                    })
                    .unwrap_or_default();
                self.snapshot = Some(snapshot);
                self.last_refresh = Instant::now();
            }
            (Err(error), _) | (_, Err(error)) => {
                self.last_refresh = Instant::now();
                self.set_message(format!("refresh failed: {error}"), false);
            }
        }
    }

    fn set_message(&mut self, message: impl Into<String>, ok: bool) {
        self.message = message.into();
        self.message_ok = ok;
        self.message_until = Some(Instant::now() + Duration::from_secs(5));
    }

    fn message(&self) -> Option<(&str, bool)> {
        if self
            .message_until
            .map(|until| until > Instant::now())
            .unwrap_or(false)
        {
            Some((&self.message, self.message_ok))
        } else {
            None
        }
    }
}

fn display_modes(cfg: &Config) -> Vec<ModeDef> {
    let mut modes = runtime::all_modes(cfg);
    modes.push(runtime::off_mode(cfg));
    modes
}

fn sort_processes(processes: &mut [ProcInfo], sort: SortMode) {
    match sort {
        SortMode::Rss => processes.sort_by(|a, b| b.rss.cmp(&a.rss)),
        SortMode::Cpu => processes.sort_by(|a, b| {
            b.cpu_usage
                .partial_cmp(&a.cpu_usage)
                .unwrap_or(std::cmp::Ordering::Equal)
        }),
        SortMode::Oom => processes.sort_by(|a, b| {
            b.oom_score
                .unwrap_or(i64::MIN)
                .cmp(&a.oom_score.unwrap_or(i64::MIN))
        }),
        SortMode::Name => processes.sort_by(|a, b| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
        }),
    }
}

pub fn run(cfg: &Config, args: &TuiArgs, config_path: Option<PathBuf>, system: bool) -> Result<()> {
    let interval = args
        .interval
        .as_deref()
        .map(humantime::parse_duration)
        .transpose()
        .map_err(|error| anyhow::anyhow!("invalid --interval: {error}"))?
        .unwrap_or_else(|| Duration::from_millis(cfg.general.interval_ms));
    let logo = logo::load()?;
    let mut app = App::new(cfg.clone(), config_path, system, interval, logo);
    app.refresh();

    execute!(io::stdout(), EnableMouseCapture)?;
    let mut terminal = ratatui::init();
    let result = app.run_loop(&mut terminal);
    let _ = execute!(io::stdout(), DisableMouseCapture);
    ratatui::restore();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ProcInfo;

    fn proc(name: &str, pid: u32, rss: u64, cpu: f32, oom: Option<i64>) -> ProcInfo {
        ProcInfo {
            pid,
            ppid: None,
            name: name.to_string(),
            exe: None,
            cmdline: String::new(),
            user: None,
            rss,
            virtual_mem: 0,
            cpu_usage: cpu,
            start_time: 1,
            oom_score: oom,
            cgroup: None,
            status: "Run".to_string(),
        }
    }

    #[test]
    fn pages_cycle_in_both_directions() {
        assert_eq!((Page::Dashboard.index() + 1) % 6, Page::Processes.index());
        assert_eq!(
            (Page::Dashboard.index() as isize - 1).rem_euclid(6) as usize,
            Page::Help.index()
        );
        assert_eq!(Page::ALL.len(), 6);
    }

    #[test]
    fn sort_modes_order_expected() {
        let mut processes = vec![
            proc("b", 1, 20, 1.0, Some(5)),
            proc("a", 2, 40, 9.0, Some(50)),
            proc("c", 3, 10, 5.0, None),
        ];
        sort_processes(&mut processes, SortMode::Rss);
        assert_eq!(processes[0].pid, 2);
        sort_processes(&mut processes, SortMode::Cpu);
        assert_eq!(processes[0].pid, 2);
        sort_processes(&mut processes, SortMode::Oom);
        assert_eq!(processes[0].pid, 2);
        sort_processes(&mut processes, SortMode::Name);
        assert_eq!(processes[0].name, "a");
    }

    #[test]
    fn sort_mode_cycles() {
        assert_eq!(SortMode::Rss.next(), SortMode::Cpu);
        assert_eq!(SortMode::Cpu.next(), SortMode::Oom);
        assert_eq!(SortMode::Oom.next(), SortMode::Name);
        assert_eq!(SortMode::Name.next(), SortMode::Rss);
    }

    #[test]
    fn dashboard_has_clickable_actions() {
        assert_eq!(DASHBOARD_ITEMS.len(), 8);
        assert!(DASHBOARD_ITEMS
            .iter()
            .any(|(item, _)| *item == DashboardItem::Quit));
    }

    fn app() -> App {
        App::new(
            Config::default(),
            None,
            false,
            Duration::from_secs(1),
            image::RgbaImage::new(2, 2),
        )
    }

    #[test]
    fn navigation_clamps_and_switches_pages() {
        let mut app = app();
        app.move_actions(-1);
        assert_eq!(app.actions_state.selected(), Some(0));
        app.move_actions(100);
        assert_eq!(
            app.actions_state.selected(),
            Some(DASHBOARD_ITEMS.len() - 1)
        );
        app.execute_dashboard(DashboardItem::Settings);
        assert_eq!(app.page, Page::Settings);
        app.execute_dashboard(DashboardItem::Processes);
        assert_eq!(app.page, Page::Processes);
        app.next_page(-1);
        assert_eq!(app.page, Page::Dashboard);
    }

    #[test]
    fn destructive_action_opens_confirmation() {
        let mut app = app();
        app.request_action(Action::Kill(proc("firefox", 42, 1, 0.0, Some(10))));
        assert!(app.confirm.is_some());
        assert!(app.running.is_none());
        app.confirm = None;
        assert!(app.confirm.is_none());
    }

    #[test]
    fn settings_adjustments_mark_dirty() {
        let mut app = app();
        app.settings_state.select(Some(2));
        app.adjust_setting(1);
        assert!(app.settings_dirty);
        assert_eq!(app.cfg.ram.warn_min_free_percent, 16.0);
    }

    #[test]
    fn mode_editor_keeps_thresholds_ordered() {
        let app = app();
        let mut editor = ModeEditor::from_mode(&app.active_mode);
        editor.focus = 2;
        editor.adjust(100.0);
        assert_eq!(editor.ram_warn, 90.0);
        editor.focus = 3;
        editor.adjust(-100.0);
        assert_eq!(editor.ram_kill, 0.0);
        editor.focus = 1;
        let before = editor.auto;
        editor.adjust(1.0);
        assert_ne!(editor.auto, before);
    }

    #[test]
    fn builtin_modes_are_available_in_tui() {
        let app = app();
        assert!(app.modes.iter().any(|mode| mode.name == "auto"));
        assert!(app.modes.iter().any(|mode| mode.name == "manual"));
        assert!(Page::ALL.contains(&Page::Modes));
        assert!(Page::ALL.contains(&Page::Logs));
    }

    #[test]
    fn selection_survives_sorting_by_pid() {
        let mut app = app();
        app.table_state.select(Some(0));
        let mut processes = vec![proc("a", 1, 10, 0.0, None), proc("b", 2, 20, 0.0, None)];
        sort_processes(&mut processes, SortMode::Rss);
        app.processes = processes;
        app.table_state.select(Some(0));
        assert_eq!(app.selected_process().unwrap().pid, 2);
    }
}
