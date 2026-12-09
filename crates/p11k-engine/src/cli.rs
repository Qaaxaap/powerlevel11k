use std::path::PathBuf;

use clap::Parser;

use crate::shell;

/// Command line. clap renders `--help`, `--version` and argument errors; the engine's own
/// messages are translated.
#[derive(Parser)]
#[command(
    name = "p11k",
    version,
    about = "p11k: a prompt engine that draws the header of zsh, bash, fish and pwsh prompts"
)]
pub(crate) struct Cli {
    /// inner shell to proxy
    #[arg(short = 's', long = "shell", value_enum)]
    pub(crate) shell: Option<shell::Shell>,

    /// start the inner shell as a login shell
    #[arg(short = 'l', long = "login")]
    pub(crate) login: bool,

    /// theme file
    #[arg(short = 'c', long = "config", value_name = "PATH")]
    pub(crate) config: Option<PathBuf>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn powershell_is_an_alias_for_pwsh() {
        let cli = Cli::try_parse_from(["p11k", "--shell", "powershell"]).expect("known alias");
        assert_eq!(cli.shell, Some(shell::Shell::Pwsh));
    }
}
