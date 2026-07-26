use std::{
    collections::HashSet,
    io::{self, Stdout},
    sync::Arc,
    time::{Duration, Instant},
};

use arboard::Clipboard;
use async_trait::async_trait;
use crossterm::{
    event::{self, Event, KeyCode, KeyEvent, KeyModifiers},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use portui_core::{
    ContainerIdentity, Exposure, NetworkSnapshot, PortBinding, PortBindingId, PortSource,
    ProcessFingerprint, TransportProtocol,
};
use portui_project::suggest_address;
use ratatui::{
    Frame, Terminal,
    backend::CrosstermBackend,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Cell, Clear, List, ListItem, Paragraph, Row, Table, TableState},
};
use thiserror::Error;
use tokio::{sync::mpsc, task::JoinHandle};

#[derive(Debug, Error)]
pub enum UiError {
    #[error("terminal error: {0}")]
    Terminal(#[from] io::Error),
    #[error("background task failed: {0}")]
    Task(String),
}

#[async_trait]
pub trait UiBackend: Send + Sync {
    async fn refresh(&self) -> Result<NetworkSnapshot, String>;
    fn cancel_refresh(&self);
    async fn terminate(&self, process: ProcessFingerprint, force: bool) -> Result<String, String>;
    async fn stop_container(&self, container: ContainerIdentity) -> Result<String, String>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    All,
    Host,
    Docker,
    Conflicts,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sort {
    Port,
    Process,
    Project,
    Source,
    Pid,
    Exposure,
}

#[derive(Debug, Default)]
struct Filters {
    tcp: bool,
    udp: bool,
    loopback: bool,
    exposed: bool,
    ipv4: bool,
    ipv6: bool,
    unknown: bool,
    http: bool,
    project: Option<String>,
    user: Option<String>,
}

#[derive(Debug)]
enum Modal {
    Help,
    Inspect,
    Filters,
    ConfirmTerminate,
    ConfirmContainer,
    ForceKill(String),
}

struct App {
    snapshot: NetworkSnapshot,
    selected_id: Option<PortBindingId>,
    table_state: TableState,
    selected_rows: HashSet<PortBindingId>,
    view: View,
    sort: Sort,
    filters: Filters,
    search: String,
    searching: bool,
    modal: Option<Modal>,
    status: String,
    quit: bool,
    focused_details: bool,
}

impl App {
    fn new(snapshot: NetworkSnapshot) -> Self {
        let selected_id = snapshot.bindings.first().map(|row| row.id.clone());
        let mut table_state = TableState::default();
        if selected_id.is_some() {
            table_state.select(Some(0));
        }
        Self {
            snapshot,
            selected_id,
            table_state,
            selected_rows: HashSet::new(),
            view: View::All,
            sort: Sort::Port,
            filters: Filters::default(),
            search: String::new(),
            searching: false,
            modal: None,
            status: "read-only · r refresh · ? help".into(),
            quit: false,
            focused_details: false,
        }
    }

    fn rows(&self) -> Vec<&PortBinding> {
        let query = self.search.to_ascii_lowercase();
        let mut rows = self
            .snapshot
            .bindings
            .iter()
            .filter(|row| match self.view {
                View::All => true,
                View::Host => row.source == PortSource::Host,
                View::Docker => row.source == PortSource::Docker,
                View::Conflicts => self.snapshot.bindings.iter().any(|other| {
                    other.id != row.id
                        && other.local_port == row.local_port
                        && other.protocol == row.protocol
                }),
            })
            .filter(|row| {
                (!self.filters.tcp || row.protocol == TransportProtocol::Tcp)
                    && (!self.filters.udp || row.protocol == TransportProtocol::Udp)
                    && (!self.filters.loopback || row.exposure == Exposure::Loopback)
                    && (!self.filters.exposed || row.exposure != Exposure::Loopback)
                    && (!self.filters.ipv4 || row.local_address.is_ipv4())
                    && (!self.filters.ipv6 || row.local_address.is_ipv6())
                    && (!self.filters.unknown || row.owner_pid.is_none())
                    && (!self.filters.http || suggest_address(row).url.is_some())
                    && self.filters.project.as_ref().is_none_or(|project| {
                        row.project.as_ref().map(|value| &value.name) == Some(project)
                    })
                    && self.filters.user.as_ref().is_none_or(|user| {
                        row.process.as_ref().and_then(|value| value.user.as_ref()) == Some(user)
                    })
            })
            .filter(|row| query.is_empty() || searchable(row).contains(&query))
            .collect::<Vec<_>>();
        rows.sort_by(|left, right| match self.sort {
            Sort::Port => left.local_port.cmp(&right.local_port),
            Sort::Process => process_name(left).cmp(process_name(right)),
            Sort::Project => project_name(left).cmp(project_name(right)),
            Sort::Source => format!("{:?}", left.source).cmp(&format!("{:?}", right.source)),
            Sort::Pid => left.owner_pid.cmp(&right.owner_pid),
            Sort::Exposure => format!("{:?}", left.exposure).cmp(&format!("{:?}", right.exposure)),
        });
        rows
    }

    fn selected(&self) -> Option<&PortBinding> {
        let rows = self.rows();
        self.selected_id
            .as_ref()
            .and_then(|id| rows.iter().find(|row| row.id == *id).copied())
            .or_else(|| rows.first().copied())
    }

    fn move_selection(&mut self, amount: isize) {
        let rows = self.rows();
        if rows.is_empty() {
            self.selected_id = None;
            self.table_state.select(None);
            return;
        }
        let current = self
            .selected_id
            .as_ref()
            .and_then(|id| rows.iter().position(|row| row.id == *id))
            .unwrap_or(0);
        let next = current
            .saturating_add_signed(amount)
            .min(rows.len().saturating_sub(1));
        self.selected_id = Some(rows[next].id.clone());
        self.table_state.select(Some(next));
    }

    fn jump(&mut self, bottom: bool) {
        let rows = self.rows();
        let index = if bottom {
            rows.len().saturating_sub(1)
        } else {
            0
        };
        self.selected_id = rows.get(index).map(|row| row.id.clone());
        self.table_state
            .select(self.selected_id.as_ref().map(|_| index));
    }

    fn replace_snapshot(&mut self, snapshot: NetworkSnapshot) {
        self.snapshot = snapshot;
        let ids = self
            .rows()
            .into_iter()
            .map(|row| row.id.clone())
            .collect::<Vec<_>>();
        if !ids.iter().any(|id| Some(id) == self.selected_id.as_ref()) {
            self.selected_id = ids.first().cloned();
        }
        let index = self
            .selected_id
            .as_ref()
            .and_then(|id| ids.iter().position(|row_id| row_id == id));
        self.table_state.select(index);
    }

    fn cycle_sort(&mut self) {
        self.sort = match self.sort {
            Sort::Port => Sort::Process,
            Sort::Process => Sort::Project,
            Sort::Project => Sort::Source,
            Sort::Source => Sort::Pid,
            Sort::Pid => Sort::Exposure,
            Sort::Exposure => Sort::Port,
        };
        self.status = format!("sorted by {:?}", self.sort).to_ascii_lowercase();
    }
}

pub async fn run(
    backend: Arc<dyn UiBackend>,
    snapshot: NetworkSnapshot,
    refresh_interval: Option<Duration>,
) -> Result<(), UiError> {
    let mut guard = TerminalGuard::enter()?;
    let mut app = App::new(snapshot);
    let mut last_refresh = Instant::now();
    let (refresh_tx, mut refresh_rx) = mpsc::channel(1);
    let mut refresh: Option<JoinHandle<()>> = None;

    loop {
        guard.terminal.draw(|frame| draw(frame, &mut app))?;
        if app.quit {
            backend.cancel_refresh();
            if let Some(task) = refresh.take() {
                task.abort();
            }
            return Ok(());
        }
        if let Ok(result) = refresh_rx.try_recv() {
            refresh.take();
            match result {
                Ok(snapshot) => {
                    app.replace_snapshot(snapshot);
                    app.status = "refreshed".into();
                }
                Err(error) => app.status = error,
            }
            last_refresh = Instant::now();
        }
        if refresh.is_none()
            && refresh_interval.is_some_and(|interval| last_refresh.elapsed() >= interval)
        {
            refresh = Some(spawn_refresh(Arc::clone(&backend), refresh_tx.clone()));
        }
        if event::poll(Duration::from_millis(100))?
            && let Event::Key(key) = event::read()?
        {
            let request_refresh = handle_key(&mut app, key, Arc::clone(&backend)).await;
            if request_refresh && refresh.is_none() {
                refresh = Some(spawn_refresh(Arc::clone(&backend), refresh_tx.clone()));
            }
        }
    }
}

fn spawn_refresh(
    backend: Arc<dyn UiBackend>,
    sender: mpsc::Sender<Result<NetworkSnapshot, String>>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let result = backend.refresh().await;
        let _ = sender.send(result).await;
    })
}

async fn handle_key(app: &mut App, key: KeyEvent, backend: Arc<dyn UiBackend>) -> bool {
    if key.code == KeyCode::Char('c') && key.modifiers == KeyModifiers::CONTROL {
        if app.modal.is_some() || app.searching {
            app.modal = None;
            app.searching = false;
        } else {
            app.quit = true;
        }
        return false;
    }
    if let Some(modal) = app.modal.take() {
        return handle_modal(app, modal, key, backend).await;
    }
    if app.searching {
        match key.code {
            KeyCode::Esc | KeyCode::Enter => app.searching = false,
            KeyCode::Backspace => {
                app.search.pop();
            }
            KeyCode::Char(character) => app.search.push(character),
            _ => {}
        }
        return false;
    }
    match (key.code, key.modifiers) {
        (KeyCode::Char('q'), _) => app.quit = true,
        (KeyCode::Char('?'), _) => app.modal = Some(Modal::Help),
        (KeyCode::Down | KeyCode::Char('j'), _) => app.move_selection(1),
        (KeyCode::Up | KeyCode::Char('k'), _) => app.move_selection(-1),
        (KeyCode::Char('g'), _) => app.jump(false),
        (KeyCode::Char('G'), _) => app.jump(true),
        (KeyCode::Tab | KeyCode::BackTab, _) => app.focused_details = !app.focused_details,
        (KeyCode::Enter, _) => app.modal = Some(Modal::Inspect),
        (KeyCode::Char('/'), _) => app.searching = true,
        (KeyCode::Esc, _) => app.search.clear(),
        (KeyCode::Char('f'), _) => app.modal = Some(Modal::Filters),
        (KeyCode::Char('z'), _) => app.cycle_sort(),
        (KeyCode::Char('r'), _) => return true,
        (KeyCode::Char(' '), _) => {
            if let Some(id) = app.selected().map(|row| row.id.clone())
                && !app.selected_rows.remove(&id)
            {
                app.selected_rows.insert(id);
            }
        }
        (KeyCode::Char('c'), _) => copy_selected(app, true),
        (KeyCode::Char('p'), _) => copy_selected(app, false),
        (KeyCode::Char('x'), _) => {
            app.status = "t terminate · K force kill · s stop container".into()
        }
        (KeyCode::Char('t'), _) => app.modal = Some(Modal::ConfirmTerminate),
        (KeyCode::Char('K'), _) => app.modal = Some(Modal::ForceKill(String::new())),
        (KeyCode::Char('s'), _) => app.modal = Some(Modal::ConfirmContainer),
        (KeyCode::Char('1'), _) => app.view = View::All,
        (KeyCode::Char('2'), _) => app.view = View::Host,
        (KeyCode::Char('3'), _) => app.view = View::Docker,
        (KeyCode::Char('4'), _) => app.view = View::Conflicts,
        (KeyCode::Char('P'), _) => {
            app.filters.project = app
                .selected()
                .and_then(|row| row.project.as_ref())
                .map(|p| p.name.clone());
        }
        (KeyCode::Char('U'), _) => {
            app.filters.user = app
                .selected()
                .and_then(|row| row.process.as_ref())
                .and_then(|p| p.user.clone());
        }
        _ => {}
    }
    false
}

async fn handle_modal(
    app: &mut App,
    mut modal: Modal,
    key: KeyEvent,
    backend: Arc<dyn UiBackend>,
) -> bool {
    match &mut modal {
        Modal::Help | Modal::Inspect => {
            if !matches!(key.code, KeyCode::Esc | KeyCode::Enter | KeyCode::Char('?')) {
                app.modal = Some(modal);
            }
        }
        Modal::Filters => match key.code {
            KeyCode::Esc | KeyCode::Enter => {}
            KeyCode::Char('t') => {
                app.filters.tcp = !app.filters.tcp;
                app.modal = Some(modal);
            }
            KeyCode::Char('u') => {
                app.filters.udp = !app.filters.udp;
                app.modal = Some(modal);
            }
            KeyCode::Char('l') => {
                app.filters.loopback = !app.filters.loopback;
                app.modal = Some(modal);
            }
            KeyCode::Char('e') => {
                app.filters.exposed = !app.filters.exposed;
                app.modal = Some(modal);
            }
            KeyCode::Char('4') => {
                app.filters.ipv4 = !app.filters.ipv4;
                app.modal = Some(modal);
            }
            KeyCode::Char('6') => {
                app.filters.ipv6 = !app.filters.ipv6;
                app.modal = Some(modal);
            }
            KeyCode::Char('?') => {
                app.filters.unknown = !app.filters.unknown;
                app.modal = Some(modal);
            }
            KeyCode::Char('h') => {
                app.filters.http = !app.filters.http;
                app.modal = Some(modal);
            }
            KeyCode::Char('x') => {
                app.filters = Filters::default();
            }
            _ => app.modal = Some(modal),
        },
        Modal::ConfirmTerminate => {
            if key.code == KeyCode::Enter {
                if let Some(process) = app.selected().and_then(|row| row.process.as_ref()) {
                    app.status = backend
                        .terminate(process.fingerprint(), false)
                        .await
                        .unwrap_or_else(|error| error);
                    return true;
                }
                app.status = "selected row has no process identity".into();
            } else if key.code != KeyCode::Esc {
                app.modal = Some(modal);
            }
        }
        Modal::ConfirmContainer => {
            if key.code == KeyCode::Enter {
                if let Some(container) = app.selected().and_then(|row| row.container.clone()) {
                    app.status = backend
                        .stop_container(container)
                        .await
                        .unwrap_or_else(|error| error);
                    return true;
                }
                app.status = "selected row is not a Docker container".into();
            } else if key.code != KeyCode::Esc {
                app.modal = Some(modal);
            }
        }
        Modal::ForceKill(input) => match key.code {
            KeyCode::Esc => {}
            KeyCode::Backspace => {
                input.pop();
                app.modal = Some(modal);
            }
            KeyCode::Char(value) if value.is_ascii_digit() => {
                input.push(value);
                app.modal = Some(modal);
            }
            KeyCode::Enter => {
                let selected = app.selected().and_then(|row| row.process.as_ref());
                if selected.is_some_and(|process| input == &process.pid.to_string()) {
                    let process = selected.expect("checked above").fingerprint();
                    app.status = backend
                        .terminate(process, true)
                        .await
                        .unwrap_or_else(|error| error);
                    return true;
                }
                app.status = "typed PID did not match".into();
                app.modal = Some(modal);
            }
            _ => app.modal = Some(modal),
        },
    }
    false
}

fn copy_selected(app: &mut App, address: bool) {
    let Some(row) = app.selected() else {
        return;
    };
    let value = if address {
        let suggestion = suggest_address(row);
        suggestion
            .url
            .map_or(suggestion.address, |url| url.to_string())
    } else {
        row.local_port.to_string()
    };
    app.status = match Clipboard::new().and_then(|mut clipboard| clipboard.set_text(&value)) {
        Ok(()) => format!("copied {value}"),
        Err(error) => format!("clipboard unavailable: {error}"),
    };
}

fn draw(frame: &mut Frame<'_>, app: &mut App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(6),
            Constraint::Length(5),
            Constraint::Length(1),
        ])
        .split(frame.area());
    draw_table(frame, chunks[0], app);
    draw_details(frame, chunks[1], app);
    let search = if app.searching {
        format!("search: {}_", app.search)
    } else {
        app.status.clone()
    };
    frame.render_widget(Paragraph::new(search), chunks[2]);
    if let Some(modal) = &app.modal {
        draw_modal(frame, app, modal);
    }
}

fn draw_table(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let narrow = area.width < 90;
    let rows = app.rows();
    let row_count = rows.len();
    let table_rows = rows
        .iter()
        .map(|row| {
            let marker = if app.selected_rows.contains(&row.id) {
                "●"
            } else {
                " "
            };
            let mut cells = vec![
                Cell::from(marker),
                Cell::from(row.local_port.to_string()),
                Cell::from(row.protocol.to_string().to_ascii_uppercase()),
                Cell::from(compact_address(row)),
                Cell::from(process_name(row).to_string()),
                Cell::from(
                    row.owner_pid
                        .map_or_else(|| "-".into(), |pid| pid.to_string()),
                ),
                Cell::from(source_name(row).to_string()),
            ];
            if !narrow {
                cells.push(Cell::from(project_name(row).to_string()));
                cells.push(Cell::from(format!("{:?}", row.state).to_ascii_uppercase()));
            }
            Row::new(cells).style(if row.exposure == Exposure::Loopback {
                Style::default()
            } else {
                Style::default().fg(Color::Yellow)
            })
        })
        .collect::<Vec<_>>();
    drop(rows);
    let mut headers = vec!["", "PORT", "PROTO", "ADDRESS", "PROCESS", "PID", "SOURCE"];
    let mut widths = vec![
        Constraint::Length(2),
        Constraint::Length(6),
        Constraint::Length(6),
        Constraint::Length(18),
        Constraint::Min(14),
        Constraint::Length(8),
        Constraint::Length(8),
    ];
    if !narrow {
        headers.extend(["PROJECT", "STATE"]);
        widths.extend([Constraint::Length(16), Constraint::Length(9)]);
    }
    let title = format!(
        " Ports · {:?} · {:?} · {} rows · updated {} · {} warnings ",
        app.view,
        app.sort,
        row_count,
        app.snapshot.generated_at.unix_timestamp(),
        app.snapshot.warnings.len()
    );
    let table = Table::new(table_rows, widths)
        .header(
            Row::new(headers).style(
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ),
        )
        .block(Block::default().borders(Borders::ALL).title(title))
        .row_highlight_style(Style::default().bg(Color::DarkGray))
        .highlight_symbol("› ");
    frame.render_stateful_widget(table, area, &mut app.table_state);
}

fn draw_details(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let details = app.selected().map_or_else(
        || vec![Line::from("No matching listeners")],
        |row| {
            let suggestion = suggest_address(row);
            vec![
                Line::from(vec![
                    Span::styled(
                        process_name(row),
                        Style::default().add_modifier(Modifier::BOLD),
                    ),
                    Span::raw(format!(
                        " · PID {} · {}",
                        row.owner_pid
                            .map_or_else(|| "-".into(), |pid| pid.to_string()),
                        project_name(row)
                    )),
                ]),
                Line::from(
                    suggestion
                        .url
                        .map_or(suggestion.address, |url| format!("{url} · inferred")),
                ),
                Line::from(
                    row.process
                        .as_ref()
                        .map_or_else(String::new, |process| process.display_command()),
                ),
            ]
        },
    );
    let block = Block::default()
        .borders(Borders::ALL)
        .title(if app.focused_details {
            " Details * "
        } else {
            " Details "
        });
    frame.render_widget(Paragraph::new(details).block(block), area);
}

fn draw_modal(frame: &mut Frame<'_>, app: &App, modal: &Modal) {
    let area = centered(frame.area(), 70, 60);
    frame.render_widget(Clear, area);
    let (title, lines) = match modal {
        Modal::Help => (
            " Help ",
            vec![
                "q quit · j/k move · g/G ends · / search · f filters".into(),
                "1 all · 2 host · 3 Docker · 4 conflicts · z sort".into(),
                "enter inspect · c copy address/URL · p copy port".into(),
                "t graceful terminate · K force kill · s stop container".into(),
                "P filter selected project · U filter selected user".into(),
            ],
        ),
        Modal::Inspect => {
            let row = app.selected();
            (
                " Inspect ",
                vec![
                    row.map(process_name).unwrap_or("-").to_string(),
                    row.and_then(|row| row.process.as_ref())
                        .map_or_else(|| "-".into(), |process| process.display_command()),
                    row.and_then(|row| row.process.as_ref())
                        .and_then(|process| process.current_directory.as_ref())
                        .map_or_else(|| "-".into(), |path| path.to_string_lossy().into_owned()),
                ],
            )
        }
        Modal::Filters => (
            " Filters ",
            vec![
                "t TCP · u UDP · l loopback · e exposed".into(),
                "4 IPv4 · 6 IPv6 · ? unknown owner · h HTTP-like".into(),
                "P/U apply selected project/user · x reset · enter close".into(),
            ],
        ),
        Modal::ConfirmTerminate => (
            " Stop host process? ",
            vec![
                "Press Enter to send the graceful termination signal.".into(),
                "Esc cancels.".into(),
            ],
        ),
        Modal::ConfirmContainer => (
            " Stop Docker container? ",
            vec![
                "Press Enter to request a graceful Docker stop.".into(),
                "Esc cancels.".into(),
            ],
        ),
        Modal::ForceKill(input) => (
            " Force kill process? ",
            vec![
                "This does not allow cleanup.".into(),
                "Type the selected PID and press Enter:".into(),
                input.clone(),
            ],
        ),
    };
    let items = lines.into_iter().map(ListItem::new).collect::<Vec<_>>();
    frame.render_widget(
        List::new(items)
            .block(Block::default().borders(Borders::ALL).title(title))
            .style(Style::default().fg(Color::White)),
        area,
    );
}

fn centered(area: Rect, width_percent: u16, height_percent: u16) -> Rect {
    let vertical = Layout::vertical([
        Constraint::Percentage((100 - height_percent) / 2),
        Constraint::Percentage(height_percent),
        Constraint::Percentage((100 - height_percent) / 2),
    ])
    .split(area);
    Layout::horizontal([
        Constraint::Percentage((100 - width_percent) / 2),
        Constraint::Percentage(width_percent),
        Constraint::Percentage((100 - width_percent) / 2),
    ])
    .split(vertical[1])[1]
}

fn searchable(row: &PortBinding) -> String {
    format!(
        "{} {} {} {} {} {} {} {}",
        row.local_port,
        row.local_address,
        row.owner_pid
            .map_or_else(String::new, |pid| pid.to_string()),
        process_name(row),
        project_name(row),
        row.container
            .as_ref()
            .map_or("", |value| value.name.as_str()),
        row.container
            .as_ref()
            .map_or("", |value| value.image.as_str()),
        row.process
            .as_ref()
            .map_or_else(String::new, |value| value.display_command())
    )
    .to_ascii_lowercase()
}

fn process_name(row: &PortBinding) -> &str {
    row.container
        .as_ref()
        .and_then(|container| container.compose_service.as_deref())
        .or_else(|| {
            row.container
                .as_ref()
                .map(|container| container.name.as_str())
        })
        .or_else(|| row.process.as_ref().map(|process| process.name.as_str()))
        .unwrap_or("<restricted>")
}

fn project_name(row: &PortBinding) -> &str {
    row.project
        .as_ref()
        .map(|project| project.name.as_str())
        .unwrap_or("-")
}

fn source_name(row: &PortBinding) -> &'static str {
    match row.source {
        PortSource::Host => "host",
        PortSource::Docker | PortSource::DockerProxy => "docker",
        PortSource::Unknown => "unknown",
    }
}

fn compact_address(row: &PortBinding) -> String {
    match row.exposure {
        Exposure::Loopback => "localhost".into(),
        Exposure::AllIpv4Interfaces => "all IPv4".into(),
        Exposure::AllIpv6Interfaces => "all IPv6".into(),
        Exposure::NetworkInterface => row.local_address.to_string(),
    }
}

struct TerminalGuard {
    terminal: Terminal<CrosstermBackend<Stdout>>,
}

impl TerminalGuard {
    fn enter() -> io::Result<Self> {
        enable_raw_mode()?;
        let mut stdout = io::stdout();
        execute!(stdout, EnterAlternateScreen)?;
        let terminal = Terminal::new(CrosstermBackend::new(stdout))?;
        Ok(Self { terminal })
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(self.terminal.backend_mut(), LeaveAlternateScreen);
        let _ = self.terminal.show_cursor();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use portui_core::{AttributionConfidence, NetworkCapabilities, ProcessIdentity, SocketState};
    use ratatui::backend::TestBackend;
    use time::OffsetDateTime;

    fn snapshot(port: u16) -> NetworkSnapshot {
        let mut binding =
            PortBinding::new(TransportProtocol::Tcp, "127.0.0.1".parse().unwrap(), port);
        binding.state = SocketState::Listen;
        binding.source = PortSource::Host;
        binding.attribution = AttributionConfidence::Confirmed;
        binding.owner_pid = Some(42);
        binding.process = Some(ProcessIdentity {
            pid: 42,
            name: "next-server".into(),
            executable: None,
            command: vec!["next".into(), "dev".into()],
            current_directory: None,
            user: Some("developer".into()),
            parent_pid: None,
            started_at: None,
            command_redacted: false,
        });
        NetworkSnapshot {
            generated_at: OffsetDateTime::UNIX_EPOCH,
            duration: Duration::ZERO,
            capabilities: NetworkCapabilities::FULL,
            bindings: vec![binding],
            warnings: Vec::new(),
        }
    }

    #[test]
    fn renders_port_and_process() {
        let backend = TestBackend::new(100, 20);
        let mut terminal = Terminal::new(backend).unwrap();
        let mut app = App::new(snapshot(3000));
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        let screen = terminal.backend().to_string();
        assert!(screen.contains("3000"));
        assert!(screen.contains("next-server"));
    }

    #[test]
    fn refresh_preserves_stable_selection() {
        let mut app = App::new(snapshot(3000));
        let selected = app.selected_id.clone();
        app.replace_snapshot(snapshot(3000));
        assert_eq!(app.selected_id, selected);
    }
}
