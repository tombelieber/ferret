//! Native shell completion generators for zsh, bash, and fish (zero dependencies).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shell {
    Zsh,
    Bash,
    Fish,
}

impl Shell {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value.to_ascii_lowercase().as_str() {
            "zsh" => Ok(Self::Zsh),
            "bash" => Ok(Self::Bash),
            "fish" => Ok(Self::Fish),
            other => Err(format!(
                "unsupported shell '{other}' (expected zsh, bash, or fish)"
            )),
        }
    }
}

pub fn script(shell: Shell) -> &'static str {
    match shell {
        Shell::Zsh => ZSH_COMPLETION,
        Shell::Bash => BASH_COMPLETION,
        Shell::Fish => FISH_COMPLETION,
    }
}

const ZSH_COMPLETION: &str = r#"#compdef ferret

_ferret() {
  local -a commands
  commands=(
    'status:Open the live Time-Machine heat dashboard'
    'monitor:Manage the opt-in read-only 24h LaunchAgent'
    'advise:Run deterministic bottleneck advisor on retained logs'
    'logs:Inspect retained local observation logs'
    'record:Run a bounded foreground observation session'
    'completion:Generate shell completion scripts'
  )

  if (( CURRENT == 2 )); then
    _describe 'command' commands
    return
  fi

  case "$words[2]" in
    status)
      _arguments \
        '(-w --watch)'{-w,--watch}'[Force live interactive dashboard]' \
        '--once[Print one snapshot and exit]' \
        '--interval[Refresh interval in seconds]:seconds:' \
        '--limit[Maximum ranked heat sources (1-10)]:count:' \
        '--no-color[Disable ANSI colors]' \
        '--no-log[Disable automatic local session logging]' \
        '--log-dir[Override private log directory]:directory:_files -/'
      ;;
    monitor)
      if (( CURRENT == 3 )); then
        local -a subcmds
        subcmds=(
          'install:Install and start com.ferret.monitor LaunchAgent'
          'status:Show LaunchAgent status and retained capacity'
          'uninstall:Stop and remove com.ferret.monitor LaunchAgent'
        )
        _describe 'subcommand' subcmds
      else
        _arguments \
          '--interval[Sampling interval in seconds (1-60)]:seconds:' \
          '--json[Emit machine-readable JSON]' \
          '--log-dir[Override private log directory]:directory:_files -/'
      fi
      ;;
    advise)
      _arguments \
        '--since[Analyze the last N hours]:hours:' \
        '--from[Window start epoch ms]:ms:' \
        '--to[Window end epoch ms]:ms:' \
        '--json[Emit machine-readable JSON]' \
        '--log-dir[Override private log directory]:directory:_files -/'
      ;;
    logs)
      _arguments \
        '--last[Number of recent sessions to summarize]:count:' \
        '--json[Emit machine-readable JSON]' \
        '--log-dir[Override private log directory]:directory:_files -/'
      ;;
    record)
      _arguments \
        '--duration[Recording duration in seconds (1-86400)]:seconds:' \
        '--interval[Sampling interval in seconds (0.25-60)]:seconds:' \
        '--log-dir[Override private log directory]:directory:_files -/'
      ;;
    completion)
      _values 'shell' zsh bash fish
      ;;
  esac
}

compdef _ferret ferret
"#;

const BASH_COMPLETION: &str = r#"_ferret_completions() {
  local cur prev cmd
  cur="${COMP_WORDS[COMP_CWORD]}"
  prev="${COMP_WORDS[COMP_CWORD-1]}"
  cmd="${COMP_WORDS[1]}"

  if [[ ${COMP_CWORD} -eq 1 ]]; then
    COMPREPLY=( $(compgen -W "status monitor advise logs record completion --help --version" -- "${cur}") )
    return 0
  fi

  case "${cmd}" in
    status)
      COMPREPLY=( $(compgen -W "--watch --once --interval --limit --no-color --no-log --log-dir" -- "${cur}") )
      ;;
    monitor)
      if [[ ${COMP_CWORD} -eq 2 ]]; then
        COMPREPLY=( $(compgen -W "install status uninstall" -- "${cur}") )
      else
        COMPREPLY=( $(compgen -W "--interval --json --log-dir" -- "${cur}") )
      fi
      ;;
    advise)
      COMPREPLY=( $(compgen -W "--since --from --to --json --log-dir" -- "${cur}") )
      ;;
    logs)
      COMPREPLY=( $(compgen -W "--last --json --log-dir" -- "${cur}") )
      ;;
    record)
      COMPREPLY=( $(compgen -W "--duration --interval --log-dir" -- "${cur}") )
      ;;
    completion)
      COMPREPLY=( $(compgen -W "zsh bash fish" -- "${cur}") )
      ;;
  esac
}

complete -F _ferret_completions ferret
"#;

const FISH_COMPLETION: &str = r#"complete -c ferret -f
complete -c ferret -n '__fish_use_subcommand' -a status -d 'Open the live Time-Machine heat dashboard'
complete -c ferret -n '__fish_use_subcommand' -a monitor -d 'Manage the opt-in read-only 24h LaunchAgent'
complete -c ferret -n '__fish_use_subcommand' -a advise -d 'Run bottleneck advisor on retained logs'
complete -c ferret -n '__fish_use_subcommand' -a logs -d 'Inspect retained local observation logs'
complete -c ferret -n '__fish_use_subcommand' -a record -d 'Run a bounded foreground recording'
complete -c ferret -n '__fish_use_subcommand' -a completion -d 'Generate shell completion script'
complete -c ferret -n '__fish_seen_subcommand_from monitor' -a 'install status uninstall'
complete -c ferret -n '__fish_seen_subcommand_from completion' -a 'zsh bash fish'
complete -c ferret -n '__fish_seen_subcommand_from status' -l watch -d 'Force live dashboard'
complete -c ferret -n '__fish_seen_subcommand_from status' -l once -d 'Print one snapshot and exit'
complete -c ferret -n '__fish_seen_subcommand_from status' -l no-color -d 'Disable ANSI colors'
complete -c ferret -n '__fish_seen_subcommand_from status' -l no-log -d 'Disable session logging'
complete -c ferret -n '__fish_seen_subcommand_from advise logs monitor' -l json -d 'Output JSON'
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_supported_shells_and_emits_non_empty_scripts() {
        for (name, shell, marker) in [
            ("zsh", Shell::Zsh, "#compdef ferret"),
            (
                "bash",
                Shell::Bash,
                "complete -F _ferret_completions ferret",
            ),
            ("fish", Shell::Fish, "complete -c ferret"),
        ] {
            assert_eq!(Shell::parse(name).unwrap(), shell);
            assert!(script(shell).contains(marker));
        }
        assert!(Shell::parse("powershell").is_err());
    }
}
