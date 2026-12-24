use std::io::{self, IsTerminal, Write};
use std::thread;
use std::time::{Duration, Instant};

use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode,
    enable_raw_mode, size,
};
use ferret::advise::{self, AdviseFilter};
use ferret::app::DashboardApp;
use ferret::cli::{self, HELP, Mode, MonitorCommand, ParseResult};
use ferret::collector::{MINIMUM_SAMPLE_INTERVAL, ProcessCollector};
use ferret::control::SysinfoSignalBackend;
use ferret::docker::DockerInspector;
use ferret::logging::{self, SessionLog};
use ferret::monitor_service;
use ferret::process::{DockerContext, HeatSource, ProcessSample};
use ferret::render::SystemSummary;
use ferret::tui::TuiKey;
use ferret::{process, render, thermal, tui, update_check};

fn main() {
    if let Err(error) = run() {
        eprintln!("ferret: {error}");
        std::process::exit(1);
    }
}

fn run() -> io::Result<()> {
    let parsed = match cli::parse(std::env::args().skip(1)) {
        Ok(parsed) => parsed,
        Err(error) => {
            eprintln!("ferret: {error}\n\n{HELP}");
            std::process::exit(2);
        }
    };

    let options = match parsed {
        ParseResult::Help => {
            println!("{HELP}");
            return Ok(());
        }
        ParseResult::Version => {
            println!("ferret {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        ParseResult::Run(options) => options,
        ParseResult::Record(options) => return ferret::recording::run(options),
        ParseResult::Logs(options) => {
            let directory = options
                .log_dir
                .map(Ok)
                .unwrap_or_else(logging::default_directory)?;
            return logging::print_report(&directory, options.last, options.json);
        }
        ParseResult::Monitor(command) => {
            return match command {
                MonitorCommand::Install {
                    interval_secs,
                    log_dir,
                } => monitor_service::install(interval_secs, log_dir),
                MonitorCommand::Status { json, log_dir } => monitor_service::status(log_dir, json),
                MonitorCommand::Uninstall => monitor_service::uninstall(),
            };
        }
        ParseResult::Advise(options) => {
            let directory = options
                .log_dir
                .map(Ok)
                .unwrap_or_else(logging::default_directory)?;
            let filter = AdviseFilter {
                since_hours: options.since_hours,
                from_ms: options.from_ms,
                to_ms: options.to_ms,
            };
            return advise::print_advice(&directory, &filter, options.json);
        }
        ParseResult::Completion(shell) => {
            print!("{}", ferret::completion::script(shell));
            return Ok(());
        }
    };

    let is_terminal = io::stdout().is_terminal();
    let live = match options.mode {
        Mode::Auto => is_terminal,
        Mode::Once => false,
        Mode::Watch => is_terminal,
    };
    let color = options.color && is_terminal && std::env::var_os("NO_COLOR").is_none();
    let cpu_window_samples = (10.0 / options.interval.as_secs_f64()).ceil() as usize;
    let process_history_samples = (600.0 / options.interval.as_secs_f64()).ceil() as usize + 1;
    let grace_samples = (4.0 / options.interval.as_secs_f64()).ceil() as usize;
    let mut docker = DockerInspector::new(Duration::from_secs(10));
    let mut collector = ProcessCollector::new();
    let mut log = if options.logging {
        let directory = options
            .log_dir
            .clone()
            .map(Ok)
            .unwrap_or_else(logging::default_directory)?;
        match SessionLog::open(&directory) {
            Ok(log) => Some(log),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                eprintln!("ferret: another recorder is already writing logs; see ferret logs");
                None
            }
            Err(error) => return Err(error),
        }
    } else {
        None
    };
    let mut last_logged: Option<Instant> = None;

    if live {
        let mut app = DashboardApp::new(
            cpu_window_samples.max(1),
            process_history_samples.max(5),
            grace_samples.max(1),
        );
        let hydrate_dir = options
            .log_dir
            .clone()
            .or_else(|| logging::default_directory().ok());
        if let Some(dir) = &hydrate_dir {
            app.hydrate_from_log_dir(dir);
        }
        let mut last_advisor_refresh = Instant::now();
        let mut signal_backend = SysinfoSignalBackend::new();
        let update_rx = if options.logging {
            let boot_summary = SystemSummary::current();
            update_check::spawn_interactive_check(
                hydrate_dir.clone(),
                boot_summary.memory_total_bytes,
            )
        } else {
            None
        };
        let mut update_announced = false;
        let _terminal = TerminalSession::enter()?;
        draw_loading()?;
        thread::sleep(MINIMUM_SAMPLE_INTERVAL);

        'dashboard: loop {
            let cycle_started = Instant::now();
            let (samples, docker_context) = collect(&mut collector, &mut docker);
            let thermal = thermal::collect();
            let summary = SystemSummary::current_with_gpu(collector.gpu_summary());
            if last_logged.is_none_or(|last| last.elapsed() >= logging::SAMPLE_PERIOD)
                && let Some(log) = &mut log
            {
                log.append(logging::observation(
                    &samples,
                    &docker_context,
                    &thermal,
                    &summary,
                ))?;
                last_logged = Some(Instant::now());
            }
            if last_advisor_refresh.elapsed() >= Duration::from_secs(30)
                && let Some(dir) = &hydrate_dir
            {
                app.hydrate_from_log_dir(dir);
                last_advisor_refresh = Instant::now();
            }
            app.set_gpu(summary.gpu);
            app.update(samples, &docker_context, thermal, options.live_limit());
            if !update_announced
                && let Some(rx) = &update_rx
                && let Ok(notice) = rx.try_recv()
            {
                app.set_notice(notice.message);
                update_announced = true;
            }
            draw(&app, &summary, color)?;

            loop {
                let remaining = options.interval.saturating_sub(cycle_started.elapsed());
                if remaining.is_zero() {
                    break;
                }
                match wait_for_input(remaining, app.tui().is_filtering())? {
                    InputEvent::Timeout => break,
                    InputEvent::Ignored => continue,
                    InputEvent::Redraw => draw(&app, &summary, color)?,
                    InputEvent::Key(key) => {
                        if matches!(key, TuiKey::Tab | TuiKey::RefreshAdvisor)
                            && let Some(dir) = &hydrate_dir
                        {
                            app.refresh_advisor(dir);
                            last_advisor_refresh = Instant::now();
                        }
                        if app.handle_key(key, &mut signal_backend) {
                            break 'dashboard;
                        }
                        draw(&app, &summary, color)?;
                    }
                }
            }
        }
    } else {
        thread::sleep(MINIMUM_SAMPLE_INTERVAL);
        let docker_context = ferret::docker::collect().unwrap_or_default();
        let samples = collector.sample();
        let summary = SystemSummary::current_with_gpu(collector.gpu_summary());
        let sources = process::attribute(&samples, &docker_context);
        if let Some(log) = &mut log {
            log.append(logging::observation(
                &samples,
                &docker_context,
                &thermal::collect(),
                &summary,
            ))?;
        }
        print_snapshot(&sources, &summary, options.limit, color)?;
    }

    if let Some(log) = &mut log {
        log.finish(if live { "user_exit" } else { "snapshot" })?;
    }
    Ok(())
}

fn collect(
    collector: &mut ProcessCollector,
    docker: &mut DockerInspector,
) -> (Vec<ProcessSample>, DockerContext) {
    let docker_context = docker.context();
    (collector.sample(), docker_context)
}

fn print_snapshot(
    sources: &[HeatSource],
    summary: &SystemSummary,
    limit: usize,
    color: bool,
) -> io::Result<()> {
    let frame = render::dashboard(
        sources,
        &thermal::collect(),
        summary,
        limit,
        terminal_width(),
        color,
    );
    print!("{frame}");
    io::stdout().flush()
}

fn draw(app: &DashboardApp, summary: &SystemSummary, color: bool) -> io::Result<()> {
    let (width, height) = terminal_dimensions();
    let frame = tui::render_dashboard(app.tui(), summary, app.thermal(), width, height, color);
    let mut stdout = io::stdout();
    execute!(stdout, MoveTo(0, 0))?;
    for line in frame.lines() {
        execute!(stdout, Clear(ClearType::CurrentLine))?;
        write!(stdout, "{line}\r\n")?;
    }
    execute!(stdout, Clear(ClearType::FromCursorDown))?;
    stdout.flush()
}

fn draw_loading() -> io::Result<()> {
    let mut stdout = io::stdout();
    execute!(stdout, MoveTo(0, 0), Clear(ClearType::All))?;
    write!(stdout, "Loading...")?;
    stdout.flush()
}

fn terminal_width() -> usize {
    terminal_dimensions().0
}

fn terminal_dimensions() -> (usize, usize) {
    size()
        .map(|(width, height)| (usize::from(width), usize::from(height)))
        .unwrap_or((80, 24))
}

enum InputEvent {
    Timeout,
    Ignored,
    Redraw,
    Key(TuiKey),
}

fn wait_for_input(timeout: Duration, filtering: bool) -> io::Result<InputEvent> {
    if !event::poll(timeout)? {
        return Ok(InputEvent::Timeout);
    }
    let event = event::read()?;
    let Event::Key(key) = event else {
        return Ok(if matches!(event, Event::Resize(_, _)) {
            InputEvent::Redraw
        } else {
            InputEvent::Ignored
        });
    };
    if key.kind != KeyEventKind::Press {
        return Ok(InputEvent::Ignored);
    }

    if filtering {
        let mapped = match key.code {
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                Some(TuiKey::Quit)
            }
            KeyCode::Esc => Some(TuiKey::Esc),
            KeyCode::Enter => Some(TuiKey::Enter),
            KeyCode::Backspace => Some(TuiKey::FilterBackspace),
            KeyCode::Char(ch) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                Some(TuiKey::FilterChar(ch))
            }
            _ => None,
        };
        return Ok(mapped.map(InputEvent::Key).unwrap_or(InputEvent::Ignored));
    }

    let mapped = match key.code {
        KeyCode::Up => Some(TuiKey::Up),
        KeyCode::Down => Some(TuiKey::Down),
        KeyCode::Right => Some(TuiKey::Right),
        KeyCode::Left => Some(TuiKey::Left),
        KeyCode::Tab => Some(TuiKey::Tab),
        KeyCode::Char(' ') => Some(TuiKey::Space),
        KeyCode::Delete => Some(TuiKey::Delete),
        KeyCode::Backspace => Some(TuiKey::Backspace),
        KeyCode::Enter => Some(TuiKey::Enter),
        KeyCode::Esc => Some(TuiKey::Esc),
        KeyCode::PageUp => Some(TuiKey::PageUp),
        KeyCode::PageDown => Some(TuiKey::PageDown),
        KeyCode::Char('/') => Some(TuiKey::FilterStart),
        KeyCode::Char('s') | KeyCode::Char('S') => Some(TuiKey::Sort),
        KeyCode::Char('p') | KeyCode::Char('P') => Some(TuiKey::Pause),
        KeyCode::Char('r') | KeyCode::Char('R') => Some(TuiKey::RefreshAdvisor),
        KeyCode::Char('e') | KeyCode::Char('E') => Some(TuiKey::Export),
        KeyCode::Char('?') => Some(TuiKey::Help),
        KeyCode::Char('q') | KeyCode::Char('Q') => Some(TuiKey::Quit),
        KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => Some(TuiKey::Quit),
        _ => None,
    };
    Ok(mapped.map(InputEvent::Key).unwrap_or(InputEvent::Ignored))
}

struct TerminalSession {
    alternate_screen: bool,
    cursor_hidden: bool,
}

impl TerminalSession {
    fn enter() -> io::Result<Self> {
        enable_raw_mode()?;
        let mut session = Self {
            alternate_screen: false,
            cursor_hidden: false,
        };
        session.alternate_screen = true;
        execute!(io::stdout(), EnterAlternateScreen)?;
        session.cursor_hidden = true;
        execute!(io::stdout(), Hide)?;
        Ok(session)
    }
}

impl Drop for TerminalSession {
    fn drop(&mut self) {
        if self.cursor_hidden {
            let _ = execute!(io::stdout(), Show);
        }
        if self.alternate_screen {
            let _ = execute!(io::stdout(), LeaveAlternateScreen);
        }
        let _ = disable_raw_mode();
    }
}
