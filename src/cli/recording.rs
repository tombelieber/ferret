use super::ParseResult;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, PartialEq)]
pub struct RecordOptions {
    pub duration: Duration,
    pub interval: Duration,
    pub log_dir: Option<PathBuf>,
}

#[derive(Debug, PartialEq)]
pub struct LogOptions {
    pub last: usize,
    pub json: bool,
    pub log_dir: Option<PathBuf>,
}

#[derive(Debug, PartialEq)]
pub enum MonitorCommand {
    Install {
        interval_secs: u64,
        log_dir: Option<PathBuf>,
    },
    Status {
        json: bool,
        log_dir: Option<PathBuf>,
    },
    Uninstall,
}

#[derive(Debug, PartialEq)]
pub struct AdviseOptions {
    pub since_hours: Option<f64>,
    pub from_ms: Option<u64>,
    pub to_ms: Option<u64>,
    pub json: bool,
    pub log_dir: Option<PathBuf>,
}

pub(super) fn parse(command: &str, args: Vec<String>) -> Result<ParseResult, String> {
    match command {
        "monitor" => parse_monitor(args),
        "advise" => parse_advise(args),
        _ => parse_record_or_logs(command, args),
    }
}

fn parse_monitor(args: Vec<String>) -> Result<ParseResult, String> {
    let mut args = args.into_iter();
    let Some(subcommand) = args.next() else {
        return Err("monitor requires a subcommand: install, status, or uninstall".into());
    };
    match subcommand.as_str() {
        "-h" | "--help" => Ok(ParseResult::Help),
        "install" => {
            let mut interval_secs = crate::monitor_service::DEFAULT_INTERVAL_SECS;
            let mut log_dir = None;
            while let Some(arg) = args.next() {
                match arg.as_str() {
                    "-h" | "--help" => return Ok(ParseResult::Help),
                    "--interval" => {
                        interval_secs = args
                            .next()
                            .ok_or("--interval requires seconds")?
                            .parse::<u64>()
                            .map_err(|_| "invalid --interval seconds")?;
                        if !(1..=60).contains(&interval_secs) {
                            return Err("--interval must be between 1 and 60 seconds".into());
                        }
                    }
                    "--log-dir" => {
                        log_dir = Some(PathBuf::from(
                            args.next().ok_or("--log-dir requires a directory")?,
                        ));
                    }
                    _ => return Err(format!("unknown monitor install option: {arg}")),
                }
            }
            Ok(ParseResult::Monitor(MonitorCommand::Install {
                interval_secs,
                log_dir,
            }))
        }
        "status" => {
            let mut json = false;
            let mut log_dir = None;
            while let Some(arg) = args.next() {
                match arg.as_str() {
                    "-h" | "--help" => return Ok(ParseResult::Help),
                    "--json" => json = true,
                    "--log-dir" => {
                        log_dir = Some(PathBuf::from(
                            args.next().ok_or("--log-dir requires a directory")?,
                        ));
                    }
                    _ => return Err(format!("unknown monitor status option: {arg}")),
                }
            }
            Ok(ParseResult::Monitor(MonitorCommand::Status {
                json,
                log_dir,
            }))
        }
        "uninstall" => {
            if let Some(arg) = args.next() {
                return match arg.as_str() {
                    "-h" | "--help" => Ok(ParseResult::Help),
                    _ => Err(format!("unknown monitor uninstall option: {arg}")),
                };
            }
            Ok(ParseResult::Monitor(MonitorCommand::Uninstall))
        }
        _ => Err(format!(
            "unknown monitor subcommand: {subcommand} (expected install, status, or uninstall)"
        )),
    }
}

fn parse_advise(args: Vec<String>) -> Result<ParseResult, String> {
    let mut args = args.into_iter();
    let mut since_hours = None;
    let mut from_ms = None;
    let mut to_ms = None;
    let mut json = false;
    let mut log_dir = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(ParseResult::Help),
            "--json" => json = true,
            "--log-dir" => {
                log_dir = Some(PathBuf::from(
                    args.next().ok_or("--log-dir requires a directory")?,
                ));
            }
            "--since" => {
                let value = args
                    .next()
                    .ok_or("--since requires a duration in hours")?
                    .parse::<f64>()
                    .map_err(|_| "invalid --since hours")?;
                if !value.is_finite() || !(0.05..=168.0).contains(&value) {
                    return Err("--since must be between 0.05 and 168 hours".into());
                }
                since_hours = Some(value);
            }
            "--from" => {
                let value = args
                    .next()
                    .ok_or("--from requires Unix milliseconds")?
                    .parse::<u64>()
                    .map_err(|_| "invalid --from milliseconds")?;
                from_ms = Some(value);
            }
            "--to" => {
                let value = args
                    .next()
                    .ok_or("--to requires Unix milliseconds")?
                    .parse::<u64>()
                    .map_err(|_| "invalid --to milliseconds")?;
                to_ms = Some(value);
            }
            _ => return Err(format!("unknown advise option: {arg}")),
        }
    }
    if since_hours.is_some() && (from_ms.is_some() || to_ms.is_some()) {
        return Err("--since cannot be combined with --from or --to".into());
    }
    if let (Some(from), Some(to)) = (from_ms, to_ms)
        && from > to
    {
        return Err("--from must be less than or equal to --to".into());
    }
    Ok(ParseResult::Advise(AdviseOptions {
        since_hours,
        from_ms,
        to_ms,
        json,
        log_dir,
    }))
}

fn parse_record_or_logs(command: &str, args: Vec<String>) -> Result<ParseResult, String> {
    let mut args = args.into_iter();
    let mut duration = 1800;
    let mut interval = 5.0;
    let mut last = 5;
    let mut json = false;
    let mut log_dir = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => return Ok(ParseResult::Help),
            "--log-dir" => {
                log_dir = Some(PathBuf::from(
                    args.next().ok_or("--log-dir requires a directory")?,
                ))
            }
            "--json" if command == "logs" => json = true,
            "--last" if command == "logs" => {
                last = args
                    .next()
                    .ok_or("--last requires a count")?
                    .parse::<usize>()
                    .map_err(|_| "invalid --last count")?;
                if !(1..=20).contains(&last) {
                    return Err("--last must be between 1 and 20".into());
                }
            }
            "--duration" if command == "record" => {
                duration = args
                    .next()
                    .ok_or("--duration requires seconds")?
                    .parse::<u64>()
                    .map_err(|_| "invalid --duration seconds")?;
                if !(1..=86400).contains(&duration) {
                    return Err("--duration must be between 1 and 86400 seconds".into());
                }
            }
            "--interval" if command == "record" => {
                interval = args
                    .next()
                    .ok_or("--interval requires seconds")?
                    .parse::<f64>()
                    .map_err(|_| "invalid --interval seconds")?;
                if !(0.25..=60.0).contains(&interval) {
                    return Err("--interval must be between 0.25 and 60 seconds".into());
                }
            }
            _ => return Err(format!("unknown {command} option: {arg}")),
        }
    }
    if command == "record" {
        Ok(ParseResult::Record(RecordOptions {
            duration: Duration::from_secs(duration),
            interval: Duration::from_secs_f64(interval),
            log_dir,
        }))
    } else {
        Ok(ParseResult::Logs(LogOptions {
            last,
            json,
            log_dir,
        }))
    }
}
