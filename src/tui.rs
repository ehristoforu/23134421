use crate::cli::TuiArgs;
use crate::config::Config;
use crate::output::fmt_bytes;
use crate::sys;
use anyhow::Result;
use crossterm::{
    cursor,
    event::{self, Event, KeyCode, KeyEventKind},
    execute,
    style::{
        Attribute, Color, Print, ResetColor, SetAttribute, SetBackgroundColor, SetForegroundColor,
    },
    terminal::{self, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen},
};
use std::io::{self, Stdout};
use std::time::{Duration, Instant};

const ACCENT: Color = Color::Rgb {
    r: 88,
    g: 199,
    b: 250,
};
const GOOD: Color = Color::Rgb {
    r: 74,
    g: 222,
    b: 128,
};
const WARN: Color = Color::Rgb {
    r: 250,
    g: 204,
    b: 21,
};
const BAD: Color = Color::Rgb {
    r: 248,
    g: 113,
    b: 113,
};
const MUTED: Color = Color::Rgb {
    r: 148,
    g: 163,
    b: 184,
};
const TEXT: Color = Color::Rgb {
    r: 226,
    g: 232,
    b: 240,
};

const MASCOT: &[&str] = &[
    "....oo........oo....",
    "...oooo......oooo...",
    "..oooooooooooooooo..",
    "..ooooooggggoooooo..",
    ".ooooogtttttggooooo.",
    ".oooogtttttttggoooo.",
    ".oooggggggggggggooo.",
    "..ooocccckcccooooo..",
    "...ccccckkkcccccc...",
    "..ccccccpppccccccc..",
    "..cccccrrrrrrccccc..",
    "...ccccrrrrrrcccc...",
    "....cccrrrrrrcccc...",
    ".....cccrrrrccc.....",
    "......rrrrrrrr......",
    "......yyyyyyyy......",
];

pub fn run(cfg: &Config, args: &TuiArgs) -> Result<()> {
    let interval = args
        .interval
        .as_deref()
        .map(humantime::parse_duration)
        .transpose()
        .map_err(|error| anyhow::anyhow!("invalid --interval: {error}"))?
        .unwrap_or_else(|| Duration::from_millis(cfg.general.interval_ms));

    terminal::enable_raw_mode()?;
    let mut out = io::stdout();
    execute!(
        out,
        EnterAlternateScreen,
        cursor::Hide,
        Clear(ClearType::All)
    )?;

    let result = run_loop(cfg, interval, &mut out);

    let restored = execute!(
        out,
        ResetColor,
        SetAttribute(Attribute::Reset),
        cursor::Show,
        LeaveAlternateScreen
    );
    let _ = terminal::disable_raw_mode();
    restored?;
    result
}

fn run_loop(cfg: &Config, interval: Duration, out: &mut Stdout) -> Result<()> {
    let started = Instant::now();
    loop {
        render(cfg, out, started.elapsed(), interval)?;
        let deadline = Instant::now() + interval;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            if event::poll(remaining.min(Duration::from_millis(250)))? {
                match event::read()? {
                    Event::Key(key) if key.kind != KeyEventKind::Release => match key.code {
                        KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
                        KeyCode::Char('r') => break,
                        _ => {}
                    },
                    Event::Resize(_, _) => break,
                    _ => {}
                }
            }
        }
    }
}

fn render(cfg: &Config, out: &mut Stdout, elapsed: Duration, interval: Duration) -> Result<()> {
    let (width, height) = terminal::size()?;
    execute!(out, cursor::MoveTo(0, 0), Clear(ClearType::All))?;

    let title = format!(
        " RAMSTER  //  AUTO MEMORY GUARD{}",
        " ".repeat(width.saturating_sub(34) as usize)
    );
    write_line(out, 0, &title, 0, ACCENT, true)?;

    if width < 62 || height < 18 {
        write_line(
            out,
            2,
            "Terminal is too small. Resize to at least 62x18.",
            0,
            WARN,
            true,
        )?;
        return Ok(());
    }

    let snap = sys::snapshot(cfg)?;
    let left_width = width.saturating_sub(24) as usize;

    write_line(
        out,
        2,
        &format!(
            " RAM    {} / {}   {:>5.1}% used   free {:<10}",
            fmt_bytes(snap.ram.used()),
            fmt_bytes(snap.ram.total),
            snap.ram.used_percent(),
            fmt_bytes(snap.ram.free)
        ),
        1,
        TEXT,
        false,
    )?;
    draw_bar(out, 3, 1, left_width, snap.ram.used_percent(), 22)?;

    let mut row = 5;
    if let Some(swap) = snap.swap {
        write_line(
            out,
            row,
            &format!(
                " SWAP   {} / {}   {:>5.1}% used   free {:<10}",
                fmt_bytes(swap.used()),
                fmt_bytes(swap.total),
                swap.used_percent(),
                fmt_bytes(swap.free)
            ),
            1,
            TEXT,
            false,
        )?;
        draw_bar(out, row + 1, 1, left_width, swap.used_percent(), 22)?;
        row += 3;
    }
    if let Some(zram) = snap.zram {
        write_line(
            out,
            row,
            &format!(
                " ZRAM   {} / {}   {:>5.1}% used   free {:<10}",
                fmt_bytes(zram.used()),
                fmt_bytes(zram.total),
                zram.used_percent(),
                fmt_bytes(zram.free)
            ),
            1,
            TEXT,
            false,
        )?;
        draw_bar(out, row + 1, 1, left_width, zram.used_percent(), 22)?;
        row += 3;
    }

    let psi = snap
        .psi
        .map(|value| {
            format!(
                "some {:.1}%  full {:.1}%",
                value.some_avg10, value.full_avg10
            )
        })
        .unwrap_or_else(|| "n/a".to_string());
    let commit = snap
        .commit
        .map(|value| format!("{:.1}%", value.used_percent()))
        .unwrap_or_else(|| "n/a".to_string());
    write_line(
        out,
        row,
        &format!(
            " PSI    {psi}   COMMIT {commit}   COMP {}",
            snap.compression.backend.as_deref().unwrap_or("none")
        ),
        1,
        TEXT,
        false,
    )?;
    write_line(
        out,
        row + 1,
        &format!(
            " LIMITS free warn <{:.0}%  kill <{:.0}%   guard PSI >{:.0}%",
            cfg.ram.warn_min_free_percent, cfg.ram.kill_min_free_percent, cfg.psi.kill_max_percent
        ),
        1,
        MUTED,
        false,
    )?;

    draw_mascot(out, width.saturating_sub(23), 2)?;

    let table_top = (row + 3).max(12);
    write_line(out, table_top, " PROCESSES", 1, ACCENT, true)?;
    write_line(
        out,
        table_top + 1,
        &format!(
            " {:>7}  {:>10}  {:>6}  {:>5}  {}",
            "PID", "RSS", "CPU%", "OOM", "NAME"
        ),
        0,
        MUTED,
        false,
    )?;

    let process_rows = height.saturating_sub(table_top + 4) as usize;
    match sys::processes() {
        Ok(mut procs) => {
            procs.sort_by(|a, b| b.rss.cmp(&a.rss));
            procs.truncate(process_rows);
            for (index, proc) in procs.iter().enumerate() {
                let name = sanitize(&proc.display_name(), width.saturating_sub(36) as usize);
                let line = format!(
                    " {:>7}  {:>10}  {:>6.1}  {:>5}  {}",
                    proc.pid,
                    fmt_bytes(proc.rss),
                    proc.cpu_usage,
                    proc.oom_score
                        .map(|value| value.to_string())
                        .unwrap_or_else(|| "-".to_string()),
                    name
                );
                write_line(
                    out,
                    table_top + 2 + index as u16,
                    &line,
                    0,
                    if index % 2 == 0 {
                        TEXT
                    } else {
                        Color::Rgb {
                            r: 203,
                            g: 213,
                            b: 225,
                        }
                    },
                    false,
                )?;
            }
        }
        Err(error) => write_line(
            out,
            table_top + 2,
            &format!(" cannot read processes: {error}"),
            0,
            BAD,
            false,
        )?,
    }

    let footer = format!(
        " q quit   r refresh   interval {:.0}s   uptime {}",
        interval.as_secs_f64(),
        fmt_duration(elapsed)
    );
    write_line(out, height.saturating_sub(1), &footer, 0, MUTED, false)?;
    Ok(())
}

fn draw_bar(
    out: &mut Stdout,
    row: u16,
    col: u16,
    width: usize,
    used_percent: f64,
    requested: usize,
) -> Result<()> {
    let bar_width = requested.min(width.saturating_sub(36)).max(8);
    let clamped = used_percent.clamp(0.0, 100.0);
    let filled = ((clamped / 100.0) * bar_width as f64).round() as usize;
    let color = if clamped >= 85.0 {
        BAD
    } else if clamped >= 65.0 {
        WARN
    } else {
        GOOD
    };
    let bar = format!(
        "{}{}",
        "█".repeat(filled),
        "░".repeat(bar_width.saturating_sub(filled))
    );
    execute!(
        out,
        cursor::MoveTo(col, row),
        SetForegroundColor(color),
        SetAttribute(Attribute::Bold),
        Print(bar),
        ResetColor,
        SetAttribute(Attribute::Reset)
    )?;
    Ok(())
}

fn draw_mascot(out: &mut Stdout, left: u16, top: u16) -> Result<()> {
    let width = MASCOT
        .iter()
        .map(|row| row.chars().count())
        .max()
        .unwrap_or(0);
    for (pair_index, pair) in MASCOT.chunks(2).enumerate() {
        let upper = pair.first().copied().unwrap_or("");
        let lower = pair.get(1).copied().unwrap_or("");
        for column in 0..width {
            let upper_pixel = upper.chars().nth(column).unwrap_or('.');
            let lower_pixel = lower.chars().nth(column).unwrap_or('.');
            let upper_color = pixel_color(upper_pixel);
            let lower_color = pixel_color(lower_pixel);
            if upper_color.is_none() && lower_color.is_none() {
                continue;
            }
            let (glyph, foreground, background) = match (upper_color, lower_color) {
                (Some(foreground), Some(background)) => ("▀", foreground, background),
                (Some(foreground), None) => ("▀", foreground, Color::Reset),
                (None, Some(background)) => ("▄", background, Color::Reset),
                (None, None) => continue,
            };
            execute!(
                out,
                cursor::MoveTo(left + column as u16, top + pair_index as u16),
                SetForegroundColor(foreground),
                SetBackgroundColor(background),
                Print(glyph),
                ResetColor
            )?;
        }
    }
    write_line(
        out,
        top + (MASCOT.len() / 2) as u16,
        " RAMSTER",
        left,
        ACCENT,
        true,
    )?;
    Ok(())
}

fn pixel_color(pixel: char) -> Option<Color> {
    match pixel {
        'o' => Some(Color::Rgb {
            r: 214,
            g: 126,
            b: 58,
        }),
        'd' => Some(Color::Rgb {
            r: 92,
            g: 64,
            b: 51,
        }),
        'c' => Some(Color::Rgb {
            r: 246,
            g: 226,
            b: 190,
        }),
        't' => Some(Color::Rgb {
            r: 74,
            g: 222,
            b: 180,
        }),
        'g' => Some(Color::Rgb {
            r: 43,
            g: 48,
            b: 74,
        }),
        'k' => Some(Color::Rgb {
            r: 16,
            g: 18,
            b: 28,
        }),
        'w' => Some(Color::Rgb {
            r: 250,
            g: 250,
            b: 250,
        }),
        'p' => Some(Color::Rgb {
            r: 222,
            g: 124,
            b: 118,
        }),
        'r' => Some(Color::Rgb {
            r: 35,
            g: 197,
            b: 94,
        }),
        'y' => Some(Color::Rgb {
            r: 245,
            g: 200,
            b: 66,
        }),
        _ => None,
    }
}

fn write_line(
    out: &mut Stdout,
    row: u16,
    text: &str,
    col: u16,
    color: Color,
    bold: bool,
) -> Result<()> {
    execute!(
        out,
        cursor::MoveTo(col, row),
        SetForegroundColor(color),
        SetAttribute(if bold {
            Attribute::Bold
        } else {
            Attribute::Reset
        }),
        Print(text),
        ResetColor,
        SetAttribute(Attribute::Reset)
    )?;
    Ok(())
}

fn sanitize(text: &str, width: usize) -> String {
    text.chars()
        .filter(|value| !value.is_control())
        .take(width)
        .collect()
}

fn fmt_duration(duration: Duration) -> String {
    let seconds = duration.as_secs();
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        (seconds / 60) % 60,
        seconds % 60
    )
}
