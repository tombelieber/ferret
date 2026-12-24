use crate::completion::Shell;
use std::time::Duration;
mod recording;
pub use recording::{AdviseOptions, LogOptions, MonitorCommand, RecordOptions};

#[derive(Debug, PartialEq)]
pub struct Options {
    pub mode: Mode,
    pub interval: Duration,
    pub limit: usize,
    pub color: bool,
    pub logging: bool,
    pub log_dir: Option<std::path::PathBuf>,
    limit_is_explicit: bool,
}

const DEFAULT_LIVE_LIMIT: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mode {
    Auto,
    Once,
    Watch,
}

#[derive(Debug, PartialEq)]
pub enum ParseResult {
    Run(Options),
    Record(RecordOptions),
    Logs(LogOptions),
    Monitor(MonitorCommand),
    Advise(AdviseOptions),
    Completion(Shell),
    Help,
    Version,
}

pub fn parse(args: impl IntoIterator<Item = String>) -> Result<ParseResult, String> {
    let mut args = args.into_iter().peekable();
    if args.peek().is_some_and(|arg| arg == "completion") {
        args.next();
        let shell_arg = args
            .next()
            .ok_or_else(|| "completion requires a shell: zsh, bash, or fish".to_owned())?;
        if let Some(extra) = args.next() {
            return Err(format!("unexpected completion argument: {extra}"));
        }
        return Ok(ParseResult::Completion(Shell::parse(&shell_arg)?));
    }
    if args
        .peek()
        .is_some_and(|arg| matches!(arg.as_str(), "record" | "logs" | "monitor" | "advise"))
    {
        let command = args.next().expect("peeked command");
        return recording::parse(&command, args.collect());
    }

    if args.peek().is_some_and(|arg| arg == "status") {
        args.next();
    }

    let mut options = Options {
        mode: Mode::Auto,
        interval: Duration::from_secs(2),
        limit: 5,
        color: true,
        logging: true,
        log_dir: None,
        limit_is_explicit: false,
    };

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(ParseResult::Help),
            "-V" | "--version" => return Ok(ParseResult::Version),
            "-w" | "--watch" => options.mode = Mode::Watch,
            "--once" => options.mode = Mode::Once,
            "--no-color" => options.color = false,
            "--no-log" => options.logging = false,
            "--log-dir" => {
                options.log_dir = Some(args.next().ok_or("--log-dir requires a directory")?.into())
            }
            "--interval" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--interval requires a number of seconds".to_owned())?;
                let seconds = value
                    .parse::<f64>()
                    .map_err(|_| format!("invalid interval: {value}"))?;
                if !(0.25..=60.0).contains(&seconds) {
                    return Err("--interval must be between 0.25 and 60 seconds".to_owned());
                }
                options.interval = Duration::from_secs_f64(seconds);
            }
            "--limit" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--limit requires a count".to_owned())?;
                let limit = value
                    .parse::<usize>()
                    .map_err(|_| format!("invalid limit: {value}"))?;
                if !(1..=10).contains(&limit) {
                    return Err("--limit must be between 1 and 10".to_owned());
                }
                options.limit = limit;
                options.limit_is_explicit = true;
            }
            _ if arg.starts_with('-') => return Err(format!("unknown option: {arg}")),
            _ => return Err(format!("unknown command: {arg}")),
        }
    }

    Ok(ParseResult::Run(options))
}

impl Options {
    pub fn live_limit(&self) -> usize {
        if self.limit_is_explicit {
            self.limit
        } else {
            DEFAULT_LIVE_LIMIT
        }
    }
}

pub const HELP: &str = "Ferret — find what's heating your Mac

Usage:
  ferret [status] [options]
  ferret monitor <install|status|uninstall> [options]
  ferret advise [--since <hours> | --from <ms> --to <ms>] [--json] [--log-dir <directory>]
  ferret logs [--last <sessions>] [--json] [--log-dir <directory>]
  ferret record [--duration <seconds>] [--interval <seconds>] [--log-dir <directory>]
  ferret completion <zsh|bash|fish>

Options:
  -w, --watch               Force the live dashboard
      --once                Print one snapshot and exit
      --interval <seconds>  Refresh interval (0.25-60, default 2)
      --limit <count>       Source cap (1-10; default 10 live, 5 once)
      --no-color            Disable terminal colors
      --no-log              Disable automatic local session logging
      --log-dir <directory> Private log directory (default ~/Library/Logs/Ferret)
  monitor                   Opt-in read-only LaunchAgent (install/status/uninstall, default 10s)
  advise                    Evidence-backed bottleneck & workflow advice from retained logs
  logs                      Inspect retained observations; --json for machine use
  record                    Headless read-only recording (default 1800s, interval 5s)
  completion                Print shell completion script for zsh, bash, or fish
  -h, --help                Show help
  -V, --version             Show version";

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn status_defaults_to_auto_dashboard() {
        let parsed = parse(args(&["status"])).unwrap();
        assert_eq!(
            parsed,
            ParseResult::Run(Options {
                mode: Mode::Auto,
                interval: Duration::from_secs(2),
                limit: 5,
                color: true,
                logging: true,
                log_dir: None,
                limit_is_explicit: false,
            })
        );
        let ParseResult::Run(options) = parsed else {
            unreachable!();
        };
        assert_eq!(options.live_limit(), 10);
    }

    #[test]
    fn parses_watch_options() {
        let parsed = parse(args(&[
            "status",
            "--watch",
            "--interval",
            "0.5",
            "--limit",
            "3",
            "--no-color",
        ]))
        .unwrap();

        assert_eq!(
            parsed,
            ParseResult::Run(Options {
                mode: Mode::Watch,
                interval: Duration::from_millis(500),
                limit: 3,
                color: false,
                logging: true,
                log_dir: None,
                limit_is_explicit: true,
            })
        );
    }

    #[test]
    fn parses_once_mode() {
        let parsed = parse(args(&["status", "--once"])).unwrap();
        assert_eq!(
            parsed,
            ParseResult::Run(Options {
                mode: Mode::Once,
                interval: Duration::from_secs(2),
                limit: 5,
                color: true,
                logging: true,
                log_dir: None,
                limit_is_explicit: false,
            })
        );
    }

    #[test]
    fn rejects_unknown_options() {
        assert_eq!(
            parse(args(&["status", "--wat"])),
            Err("unknown option: --wat".into())
        );
    }

    #[test]
    fn parses_zero_arg_default_and_completion_shells() {
        assert!(matches!(parse(args(&[])), Ok(ParseResult::Run(_))));
        assert_eq!(
            parse(args(&["completion", "zsh"])),
            Ok(ParseResult::Completion(Shell::Zsh))
        );
        assert_eq!(
            parse(args(&["completion", "fish"])),
            Ok(ParseResult::Completion(Shell::Fish))
        );
        assert!(parse(args(&["completion"])).is_err());
        assert!(parse(args(&["completion", "cmd"])).is_err());
    }
}
