use super::{settings, App, ModeEditor, Page, DASHBOARD_ITEMS};
use crate::config::Config;
use crate::model::{Snapshot, Usage};
use crate::output::fmt_bytes;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Borders, Cell, Clear, Gauge, List, ListItem, Paragraph, Row, Table, Wrap,
};
use ratatui::Frame;

const BG: Color = Color::Rgb(23, 21, 34);
const PANEL: Color = Color::Rgb(36, 31, 49);
const ACCENT: Color = Color::Rgb(232, 168, 124);
const TEXT: Color = Color::Rgb(243, 230, 208);
const MUTED: Color = Color::Rgb(154, 143, 134);
const GOOD: Color = Color::Rgb(90, 214, 176);
const WARN: Color = Color::Rgb(245, 196, 81);
const BAD: Color = Color::Rgb(242, 122, 106);

pub fn draw(frame: &mut Frame<'_>, app: &mut App) {
    let area = frame.area();
    frame.render_widget(
        Block::default().style(Style::default().bg(BG).fg(TEXT)),
        area,
    );
    if area.width < 80 || area.height < 24 {
        frame.render_widget(
            Paragraph::new("Terminal is too small. Resize to at least 80x24.")
                .style(Style::default().fg(WARN).bg(BG))
                .block(panel(" ramster ")),
            area,
        );
        return;
    }

    let outer = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(MUTED))
        .title(Span::styled(
            " ramster memory guard ",
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        ));
    let inner = outer.inner(area);
    frame.render_widget(outer, area);
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .split(inner);

    draw_header(frame, app, rows[0]);
    frame.render_widget(
        Paragraph::new("─".repeat(inner.width as usize)).style(Style::default().fg(MUTED)),
        rows[1],
    );
    match app.page {
        Page::Dashboard => draw_dashboard(frame, app, rows[2]),
        Page::Processes => draw_processes(frame, app, rows[2]),
        Page::Modes => draw_modes(frame, app, rows[2]),
        Page::Logs => draw_logs(frame, app, rows[2]),
        Page::Settings => draw_settings(frame, app, rows[2]),
        Page::Help => draw_help(frame, app, rows[2]),
    }
    draw_footer(frame, app, rows[3]);
    draw_modal(frame, app);
}

fn draw_header(frame: &mut Frame<'_>, app: &mut App, area: Rect) {
    let chunks = Layout::horizontal([Constraint::Length(12), Constraint::Min(0)]).split(area);
    frame.render_widget(
        Paragraph::new(" RAMSTER").style(Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
        chunks[0],
    );
    let constraints: Vec<Constraint> = Page::ALL
        .iter()
        .map(|page| Constraint::Length(page.title().len() as u16 + 2))
        .collect();
    let tabs = Layout::horizontal(constraints).split(chunks[1]);
    app.tab_rects.clear();
    for (index, page) in Page::ALL.iter().enumerate() {
        let rect = tabs[index];
        if rect.width == 0 {
            continue;
        }
        let style = if app.page == *page {
            Style::default()
                .fg(BG)
                .bg(ACCENT)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(MUTED).bg(BG)
        };
        frame.render_widget(
            Paragraph::new(format!(" {} ", page.title())).style(style),
            rect,
        );
        app.tab_rects.push((rect, *page));
    }
}

fn draw_footer(frame: &mut Frame<'_>, app: &App, area: Rect) {
    let (text, color) = if let Some((label, _)) = &app.running {
        (format!(" working: {label}..."), WARN)
    } else if let Some((message, ok)) = app.message() {
        (format!(" {message}"), if ok { GOOD } else { BAD })
    } else {
        let hints = match app.page {
            Page::Dashboard => {
                "up/down select  enter run  t trim  c clean  a thaw all  e compression  q close"
            }
            Page::Processes => {
                "up/down select  f freeze  t thaw  x kill  a thaw all  s sort  r refresh  q close"
            }
            Page::Modes => {
                "up/down select  enter activate  n new custom  d delete  o off  r refresh  q close"
            }
            Page::Logs => "up/down scroll  pgup/pgdn page  g/G ends  l reload  r refresh  q close",
            Page::Settings => {
                "up/down select  left/right adjust  enter toggle  s save  l reload  q close"
            }
            Page::Help => "1-6 pages  tab next  r refresh  q close",
        };
        (format!(" {hints}"), MUTED)
    };
    frame.render_widget(
        Paragraph::new(clip(&text, area.width as usize)).style(Style::default().fg(color)),
        area,
    );
}

fn draw_dashboard(frame: &mut Frame<'_>, app: &mut App, area: Rect) {
    let snapshot = app.snapshot.clone();
    let columns =
        Layout::horizontal([Constraint::Percentage(56), Constraint::Percentage(44)]).split(area);
    let graph_height = if columns[0].height >= 21 { 4 } else { 0 };
    let rows = Layout::vertical([
        Constraint::Length(3),
        Constraint::Length(3),
        Constraint::Length(graph_height),
        Constraint::Length(7),
        Constraint::Min(4),
    ])
    .split(columns[0]);

    if let Some(snapshot) = snapshot.as_ref() {
        draw_usage(frame, rows[0], " RAM ", snapshot.ram);
        let pool = snapshot.zram.or(snapshot.swap);
        draw_pool(frame, rows[1], pool);
        if graph_height > 0 {
            draw_graphs(frame, app, rows[2]);
        }
        draw_stats(frame, app, rows[3], snapshot);
    } else {
        frame.render_widget(
            Paragraph::new(" loading...")
                .style(Style::default().fg(MUTED))
                .block(panel(" MEMORY ")),
            rows[0],
        );
    }
    draw_actions(frame, app, rows[4]);
    draw_logo_panel(frame, app, columns[1], snapshot.as_ref());
}

fn draw_usage(frame: &mut Frame<'_>, area: Rect, title: &str, usage: Usage) {
    let ratio = (usage.used_percent() / 100.0).clamp(0.0, 1.0);
    let gauge = Gauge::default()
        .block(panel(title))
        .gauge_style(
            Style::default()
                .fg(meter_color(usage.used_percent()))
                .bg(PANEL),
        )
        .ratio(ratio)
        .label(format!(
            "{} / {}  ·  {:.1}%",
            fmt_bytes(usage.used()),
            fmt_bytes(usage.total),
            usage.used_percent()
        ));
    frame.render_widget(gauge, area);
}

fn draw_pool(frame: &mut Frame<'_>, area: Rect, usage: Option<Usage>) {
    match usage {
        Some(usage) => draw_usage(frame, area, " SWAP / ZRAM ", usage),
        None => frame.render_widget(
            Paragraph::new(" no swap or zram configured")
                .style(Style::default().fg(MUTED))
                .block(panel(" SWAP / ZRAM ")),
            area,
        ),
    }
}

fn draw_stats(frame: &mut Frame<'_>, app: &App, area: Rect, snapshot: &Snapshot) {
    let psi = snapshot
        .psi
        .map(|psi| format!("some {:.1}%  full {:.1}%", psi.some_avg10, psi.full_avg10))
        .unwrap_or_else(|| "n/a".to_string());
    let commit = snapshot
        .commit
        .map(|commit| format!("{:.1}% used", commit.used_percent()))
        .unwrap_or_else(|| "n/a".to_string());
    let compression = format!(
        "{}  {}",
        snapshot.compression.backend.as_deref().unwrap_or("none"),
        snapshot.compression.detail
    );
    let mode = format!(
        "{}  ·  {}",
        app.active_mode.label,
        if app.active_mode.auto {
            "auto"
        } else {
            "manual"
        }
    );
    let advice = app
        .runtime_state
        .as_ref()
        .and_then(|state| state.recommendations.first())
        .or_else(|| {
            app.local_analysis
                .as_ref()
                .and_then(|analysis| analysis.recommendations.first())
        })
        .cloned()
        .unwrap_or_else(|| "analyzing".to_string());
    let lines = vec![
        stat_line("MODE", &mode),
        stat_line("PSI", &psi),
        stat_line("COMMIT", &commit),
        stat_line("COMP", &compression),
        stat_line(
            "LIMITS",
            &format!(
                "warn <{:.0}%  kill <{:.0}%  psi >{:.0}%",
                app.active_mode.ram_warn, app.active_mode.ram_kill, app.active_mode.psi_kill
            ),
        ),
        stat_line("ADVICE", &advice),
    ];
    frame.render_widget(Paragraph::new(lines).block(panel(" STATUS ")), area);
}

fn draw_graphs(frame: &mut Frame<'_>, app: &App, area: Rect) {
    let columns =
        Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)]).split(area);
    let ram: Vec<u64> = app.ram_history.iter().copied().collect();
    let psi: Vec<u64> = app.psi_history.iter().copied().collect();
    let ram_text = spark_line(&ram, columns[0].width.saturating_sub(2) as usize);
    let psi_text = spark_line(&psi, columns[1].width.saturating_sub(2) as usize);
    frame.render_widget(
        Paragraph::new(ram_text)
            .block(panel(" RAM USED % "))
            .style(Style::default().fg(ACCENT)),
        columns[0],
    );
    frame.render_widget(
        Paragraph::new(psi_text)
            .block(panel(" PSI SOME % "))
            .style(Style::default().fg(GOOD)),
        columns[1],
    );
}

fn spark_line(values: &[u64], width: usize) -> String {
    const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    if width == 0 || values.is_empty() {
        return String::new();
    }
    let start = values.len().saturating_sub(width);
    values[start..]
        .iter()
        .map(|value| {
            let index = ((*value).min(100) as f64 / 100.0 * 7.0).round() as usize;
            BARS[index.min(7)]
        })
        .collect()
}

fn stat_line(label: &str, value: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(
            format!(" {label:<8}"),
            Style::default().fg(MUTED).add_modifier(Modifier::BOLD),
        ),
        Span::styled(clip(value, 64), Style::default().fg(TEXT)),
    ])
}

fn draw_actions(frame: &mut Frame<'_>, app: &mut App, area: Rect) {
    let block = panel(" ACTIONS ")
        .title_bottom(Line::from(" enter run ").style(Style::default().fg(MUTED).bg(BG)));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let items: Vec<ListItem> = DASHBOARD_ITEMS
        .iter()
        .map(|(_, label)| ListItem::new(format!(" {label}")))
        .collect();
    let list = List::new(items)
        .highlight_style(
            Style::default()
                .fg(BG)
                .bg(ACCENT)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("> ");
    frame.render_stateful_widget(list, inner, &mut app.actions_state);

    app.action_rects.clear();
    let offset = app.actions_state.offset();
    for row in 0..inner.height as usize {
        let index = offset + row;
        if index >= DASHBOARD_ITEMS.len() {
            break;
        }
        app.action_rects.push((
            Rect {
                x: inner.x,
                y: inner.y + row as u16,
                width: inner.width,
                height: 1,
            },
            index,
        ));
    }
}

fn draw_logo_panel(frame: &mut Frame<'_>, app: &App, area: Rect, snapshot: Option<&Snapshot>) {
    let rows = Layout::vertical([Constraint::Min(0), Constraint::Length(9)]).split(area);
    let block = panel(" RAMSTER ")
        .title_bottom(Line::from(" assets/ramster.svg ").style(Style::default().fg(MUTED)));
    let inner = block.inner(rows[0]);
    frame.render_widget(block, rows[0]);
    super::logo::draw(frame.buffer_mut(), inner, &app.logo);

    let compression = snapshot
        .map(|snapshot| {
            format!(
                "{} {}",
                snapshot.compression.backend.as_deref().unwrap_or("none"),
                snapshot.compression.detail
            )
        })
        .unwrap_or_else(|| "loading".to_string());
    let (score, verdict) = app
        .runtime_state
        .as_ref()
        .map(|state| (state.score, state.verdict.clone()))
        .or_else(|| {
            app.local_analysis.as_ref().map(|analysis| {
                (
                    analysis.score,
                    format!("{:?}", analysis.verdict).to_lowercase(),
                )
            })
        })
        .unwrap_or((0, "waiting".to_string()));
    let stale_after = (app.interval.as_millis() as i64 * 3).max(15_000);
    let daemon = match app.runtime_state.as_ref() {
        Some(state) if crate::runtime::state_age_ms(state) < stale_after && state.running => {
            format!("online · pid {}", state.pid)
        }
        _ => "offline".to_string(),
    };
    let advice = app
        .runtime_state
        .as_ref()
        .and_then(|state| state.recommendations.first())
        .or_else(|| {
            app.local_analysis
                .as_ref()
                .and_then(|analysis| analysis.recommendations.first())
        })
        .cloned()
        .unwrap_or_else(|| "no sample yet".to_string());
    let risk = app
        .runtime_state
        .as_ref()
        .and_then(|state| state.risks.first())
        .or_else(|| {
            app.local_analysis
                .as_ref()
                .and_then(|analysis| analysis.risks.first())
        })
        .map(|risk| format!("{} {} · {}", risk.name, fmt_bytes(risk.rss), risk.score))
        .unwrap_or_else(|| "none".to_string());
    let lines = vec![
        stat_line(
            "DAEMON",
            &format!("{daemon}  ·  {:.1}s", app.interval.as_secs_f64()),
        ),
        stat_line(
            "MODE",
            &format!(
                "{} {}",
                app.active_mode.label,
                if app.active_mode.auto {
                    "auto"
                } else {
                    "manual"
                }
            ),
        ),
        stat_line("SCORE", &format!("{score}/100  ·  {verdict}")),
        stat_line("TOP RISK", &risk),
        stat_line("ADVICE", &advice),
        stat_line("COMP", &compression),
        stat_line("FROZEN", &format!("{} apps", app.frozen_pids.len())),
    ];
    frame.render_widget(Paragraph::new(lines).block(panel(" ANALYZER ")), rows[1]);
}

fn draw_processes(frame: &mut Frame<'_>, app: &mut App, area: Rect) {
    let title = format!(
        " PROCESSES · {} · sort {} ",
        app.processes.len(),
        app.sort.label()
    );
    let block = panel_owned(title).title_bottom(
        Line::from(" f freeze  t thaw  x kill  s sort ").style(Style::default().fg(MUTED).bg(BG)),
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    app.table_rect = inner;
    if app.processes.is_empty() {
        frame.render_widget(
            Paragraph::new(" no processes").style(Style::default().fg(MUTED)),
            inner,
        );
        return;
    }

    let header = Row::new(vec!["PID", "RSS", "CPU%", "OOM", "F", "NAME"])
        .style(Style::default().fg(MUTED).add_modifier(Modifier::BOLD));
    let rows: Vec<Row> = app
        .processes
        .iter()
        .map(|process| {
            Row::new(vec![
                Cell::from(process.pid.to_string()),
                Cell::from(fmt_bytes(process.rss)),
                Cell::from(format!("{:.1}", process.cpu_usage)),
                Cell::from(
                    process
                        .oom_score
                        .map(|score| score.to_string())
                        .unwrap_or_else(|| "-".to_string()),
                ),
                Cell::from(if app.frozen_pids.contains(&process.pid) {
                    "●"
                } else {
                    ""
                }),
                Cell::from(process.display_name()),
            ])
        })
        .collect();
    let widths = [
        Constraint::Length(7),
        Constraint::Length(10),
        Constraint::Length(6),
        Constraint::Length(5),
        Constraint::Length(3),
        Constraint::Min(12),
    ];
    let table = Table::new(rows, widths)
        .header(header)
        .column_spacing(1)
        .highlight_symbol("> ")
        .row_highlight_style(
            Style::default()
                .fg(ACCENT)
                .bg(PANEL)
                .add_modifier(Modifier::BOLD),
        );
    frame.render_stateful_widget(table, inner, &mut app.table_state);
}

fn draw_modes(frame: &mut Frame<'_>, app: &mut App, area: Rect) {
    let title = format!(
        " MODES · active {} · built-in and custom ",
        app.active_mode.label
    );
    let block = panel_owned(title).title_bottom(
        Line::from(" n new  d delete  o off ").style(Style::default().fg(MUTED).bg(BG)),
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    app.modes_rect = inner;
    let current = app.active_mode.name.clone();
    let items: Vec<ListItem> = app
        .modes
        .iter()
        .map(|mode| {
            let marker = if mode.name == current { "●" } else { "○" };
            let kind = if mode.auto { "auto" } else { "manual" };
            let custom = if mode.custom { "custom" } else { "built-in" };
            ListItem::new(Line::from(vec![
                Span::styled(
                    format!(" {marker} {:<20}", mode.label),
                    Style::default()
                        .fg(if mode.name == current { ACCENT } else { TEXT })
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(format!("{kind:<8}"), Style::default().fg(MUTED)),
                Span::styled(
                    format!(
                        "ram <{:.0}/{:.0}%  psi >{:.0}/{:.0}%  ",
                        mode.ram_warn, mode.ram_kill, mode.psi_warn, mode.psi_kill
                    ),
                    Style::default().fg(TEXT),
                ),
                Span::styled(
                    format!("{custom}  {}", mode.note),
                    Style::default().fg(MUTED),
                ),
            ]))
        })
        .collect();
    let list = List::new(items)
        .highlight_style(Style::default().bg(PANEL).fg(ACCENT))
        .highlight_symbol("> ");
    frame.render_stateful_widget(list, inner, &mut app.modes_state);
}

fn draw_logs(frame: &mut Frame<'_>, app: &App, area: Rect) {
    let title = format!(" LOGS · {} events · newest first below ", app.logs.len());
    let block = panel_owned(title)
        .title_bottom(Line::from(" l reload  g/G ends ").style(Style::default().fg(MUTED).bg(BG)));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if app.logs.is_empty() {
        frame.render_widget(
            Paragraph::new(
                " no events yet; the background daemon writes analysis and actions here",
            )
            .style(Style::default().fg(MUTED)),
            inner,
        );
        return;
    }
    let visible = inner.height.max(1) as usize;
    let end = app.logs.len().saturating_sub(app.log_scroll);
    let start = end.saturating_sub(visible);
    let lines: Vec<Line> = app.logs[start..end]
        .iter()
        .map(|event| {
            let seconds = (event.ts_ms / 1000).rem_euclid(86_400);
            let color = match event.kind.as_str() {
                "action" => ACCENT,
                "analysis" => GOOD,
                "mode" => WARN,
                "engine" | "config" | "tray" => BAD,
                _ => MUTED,
            };
            Line::from(vec![
                Span::styled(
                    format!(
                        " {:02}:{:02}:{:02} ",
                        seconds / 3600,
                        (seconds / 60) % 60,
                        seconds % 60
                    ),
                    Style::default().fg(MUTED),
                ),
                Span::styled(
                    format!("{:<9}", event.kind),
                    Style::default().fg(color).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    clip(&event.message, inner.width.saturating_sub(22) as usize),
                    Style::default().fg(TEXT),
                ),
            ])
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

fn draw_settings(frame: &mut Frame<'_>, app: &mut App, area: Rect) {
    let path = app
        .config_path
        .clone()
        .unwrap_or_else(|| Config::default_path(app.system));
    let title = format!(
        " SETTINGS{} · {} ",
        if app.settings_dirty { " *" } else { "" },
        path.display()
    );
    let block = panel_owned(title)
        .title_bottom(Line::from(" s save  l reload ").style(Style::default().fg(MUTED).bg(BG)));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    app.settings_rect = inner;
    let items: Vec<ListItem> = settings::ALL
        .iter()
        .map(|id| {
            ListItem::new(Line::from(vec![
                Span::styled(
                    format!(" {:<26}", settings::label(*id)),
                    Style::default().fg(TEXT),
                ),
                Span::styled(
                    format!("{:<18}", settings::value(&app.cfg, *id)),
                    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
                ),
                Span::styled(settings::hint(*id), Style::default().fg(MUTED)),
            ]))
        })
        .collect();
    let list = List::new(items)
        .highlight_style(Style::default().bg(PANEL).fg(ACCENT))
        .highlight_symbol("> ");
    frame.render_stateful_widget(list, inner, &mut app.settings_state);
}

fn draw_help(frame: &mut Frame<'_>, app: &App, area: Rect) {
    let columns =
        Layout::horizontal([Constraint::Percentage(62), Constraint::Percentage(38)]).split(area);
    let lines = vec![
        Line::from(Span::styled(
            " GLOBAL",
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        )),
        help_line("1-6 / Tab", "switch page"),
        help_line("arrow keys", "move selection"),
        help_line("Enter", "run selected action"),
        help_line("r / F5", "refresh snapshot"),
        help_line("q / Ctrl+C", "close TUI; background guard keeps running"),
        Line::from(""),
        Line::from(Span::styled(
            " PROCESSES",
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        )),
        help_line("f / t", "freeze or thaw selected process"),
        help_line("x", "kill selected process (confirmation)"),
        help_line("a", "thaw all frozen processes"),
        help_line("s", "cycle sort mode"),
        Line::from(""),
        Line::from(Span::styled(
            " SETTINGS",
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        )),
        help_line("left / right", "adjust value"),
        help_line("Enter", "toggle boolean"),
        help_line("s / l", "save or reload config"),
        Line::from(""),
        Line::from(Span::styled(
            " MODES",
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        )),
        help_line("Enter / o", "activate selected mode or turn off"),
        help_line("n / d", "new custom mode / delete custom mode"),
        help_line("Tab / arrows", "editor field / adjust value"),
        help_line("a / Enter", "toggle auto / save custom mode"),
        Line::from(""),
        Line::from(Span::styled(
            " LOGS",
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        )),
        help_line("up / down", "scroll events"),
        help_line("l / g / G", "reload / newest / oldest"),
        Line::from(""),
        Line::from(Span::styled(
            " Mouse: click tabs, actions, process rows, modes and settings.",
            Style::default().fg(MUTED),
        )),
    ];
    frame.render_widget(
        Paragraph::new(lines)
            .block(panel(" HELP "))
            .wrap(Wrap { trim: true }),
        columns[0],
    );
    draw_logo_panel(frame, app, columns[1], app.snapshot.as_ref());
}

fn draw_modal(frame: &mut Frame<'_>, app: &mut App) {
    if let Some(editor) = &app.editor {
        draw_editor(frame, editor);
        return;
    }
    let Some((title, body, destructive)) = app.confirm.as_ref().map(|confirm| {
        (
            confirm.title.clone(),
            confirm.body.clone(),
            confirm.action.destructive(),
        )
    }) else {
        return;
    };
    let area = frame.area();
    let width = area.width.saturating_sub(16).min(72).max(40);
    let height = 8u16.min(area.height.saturating_sub(4)).max(6);
    let popup = Rect {
        x: area.x + (area.width.saturating_sub(width)) / 2,
        y: area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    };
    frame.render_widget(Clear, popup);
    let border = if destructive { BAD } else { ACCENT };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(border))
        .style(Style::default().bg(PANEL))
        .title(Span::styled(
            format!(" {title} "),
            Style::default().fg(border).add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    let rows = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).split(inner);
    frame.render_widget(
        Paragraph::new(format!("{body}\n\nPress Y to confirm, N to cancel."))
            .style(Style::default().fg(TEXT).bg(PANEL))
            .wrap(Wrap { trim: true }),
        rows[0],
    );
    let buttons =
        Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)]).split(rows[1]);
    frame.render_widget(
        Paragraph::new("[ YES ]")
            .alignment(Alignment::Center)
            .style(
                Style::default()
                    .fg(BG)
                    .bg(if destructive { BAD } else { GOOD })
                    .add_modifier(Modifier::BOLD),
            ),
        buttons[0],
    );
    frame.render_widget(
        Paragraph::new("[ NO ]")
            .alignment(Alignment::Center)
            .style(Style::default().fg(TEXT).bg(PANEL)),
        buttons[1],
    );
    app.confirm_yes = buttons[0];
    app.confirm_no = buttons[1];
}

fn draw_editor(frame: &mut Frame<'_>, editor: &ModeEditor) {
    let area = frame.area();
    let width = area.width.saturating_sub(12).min(68).max(48);
    let height = 14u16.min(area.height.saturating_sub(2)).max(12);
    let popup = Rect {
        x: area.x + (area.width.saturating_sub(width)) / 2,
        y: area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    };
    frame.render_widget(Clear, popup);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(ACCENT))
        .style(Style::default().bg(PANEL))
        .title(Span::styled(
            " NEW CUSTOM MODE ",
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    let rows = Layout::vertical([Constraint::Min(0), Constraint::Length(2)]).split(inner);
    let field = |index: usize, label: &str, value: String| -> Line<'static> {
        let focused = editor.focus == index;
        Line::from(vec![
            Span::styled(
                format!(" {} {label:<10}", if focused { ">" } else { " " }),
                Style::default()
                    .fg(if focused { ACCENT } else { MUTED })
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("{value:<24}"),
                Style::default()
                    .fg(if focused { BG } else { TEXT })
                    .bg(if focused { ACCENT } else { PANEL }),
            ),
            Span::styled(
                if index == 0 && focused {
                    "type name"
                } else if index == 1 {
                    "a toggles"
                } else {
                    "left/right adjusts"
                },
                Style::default().fg(MUTED),
            ),
        ])
    };
    let lines = vec![
        field(0, "NAME", editor.name.clone()),
        field(
            1,
            "AUTO",
            if editor.auto { "on" } else { "off" }.to_string(),
        ),
        field(2, "RAM WARN", format!("{:.1}%", editor.ram_warn)),
        field(3, "RAM KILL", format!("{:.1}%", editor.ram_kill)),
        field(4, "PSI WARN", format!("{:.1}%", editor.psi_warn)),
        field(5, "PSI KILL", format!("{:.1}%", editor.psi_kill)),
        Line::from(""),
        Line::from(Span::styled(
            format!(
                " sensitivity {:.2}  ·  warn must be above kill",
                editor.sensitivity
            ),
            Style::default().fg(MUTED),
        )),
    ];
    frame.render_widget(Paragraph::new(lines), rows[0]);
    frame.render_widget(
        Paragraph::new(" tab field  arrows adjust  a auto  enter save  esc cancel")
            .style(Style::default().fg(ACCENT))
            .alignment(Alignment::Center),
        rows[1],
    );
}

fn panel(title: &str) -> Block<'static> {
    Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(MUTED))
        .style(Style::default().bg(BG))
        .title(Span::styled(
            title.to_string(),
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        ))
}

fn panel_owned(title: String) -> Block<'static> {
    Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(MUTED))
        .style(Style::default().bg(BG))
        .title(Span::styled(
            title,
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        ))
}

fn help_line(keys: &str, action: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(
            format!("  {keys:<14}"),
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        ),
        Span::styled(action.to_string(), Style::default().fg(TEXT)),
    ])
}

fn meter_color(percent: f64) -> Color {
    if percent >= 85.0 {
        BAD
    } else if percent >= 65.0 {
        WARN
    } else {
        GOOD
    }
}

fn clip(text: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    let mut chars = text.chars();
    let clipped: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() {
        let mut out: String = clipped.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    } else {
        clipped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_bounds_text() {
        assert_eq!(clip("hello", 10), "hello");
        assert_eq!(clip("hello", 5), "hello");
        assert_eq!(clip("hello", 4), "hel…");
        assert_eq!(clip("hello", 0), "");
    }

    #[test]
    fn meter_colors_follow_pressure() {
        assert_eq!(meter_color(10.0), GOOD);
        assert_eq!(meter_color(70.0), WARN);
        assert_eq!(meter_color(90.0), BAD);
    }

    #[test]
    fn sparkline_is_bounded_and_scaled() {
        assert!(spark_line(&[], 10).is_empty());
        let line = spark_line(&[0, 50, 100, 100], 3);
        assert_eq!(line.chars().count(), 3);
        assert_eq!(line.chars().last(), Some('█'));
    }

    #[test]
    fn palette_keeps_source_background() {
        assert_eq!(BG, Color::Rgb(23, 21, 34));
        assert_eq!(ACCENT, Color::Rgb(232, 168, 124));
    }
}
