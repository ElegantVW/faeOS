use clap::{Args, Parser, Subcommand};
use std::path::Path;

#[derive(Debug, Parser)]
#[command(name = "ether", version, about = "Network paths and weaves for faeOS")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    Net,
    #[command(alias = "vpn")]
    Veil(VeilArgs),
    Bridge {
        #[arg(long)]
        quiet: bool,
    },
    Ap {
        #[arg(value_parser = ["on", "off", "status"], default_value = "status")]
        action: String,
    },
    Speakers(SpeakerArgs),
    Link(LinkArgs),
    About,
    Status,
}

#[derive(Debug, Args)]
struct VeilArgs {
    #[arg(value_parser = ["on", "off", "status", "toggle", "raise", "up", "lower", "down", "check"], default_value = "toggle")]
    action: String,
    #[arg(long)]
    name: Option<String>,
}

#[derive(Debug, Args)]
struct SpeakerArgs {
    #[arg(value_parser = ["list", "status", "pause", "resume", "stop", "next", "prev", "vol", "mute", "cast", "play"], default_value = "list")]
    action: String,
    value: Option<String>,
    #[arg(short, long)]
    speaker: Option<String>,
    #[arg(long)]
    cached: bool,
}

#[derive(Debug, Args)]
struct LinkArgs {
    target: Option<String>,
    #[arg(long)]
    json: bool,
    #[arg(long)]
    dry_run: bool,
    #[arg(short, long)]
    quiet: bool,
}

pub fn run() -> Result<i32, String> {
    let uid = unsafe { libc::getuid() };
    std::env::set_var(
        "XDG_RUNTIME_DIR",
        std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| format!("/run/user/{uid}")),
    );
    std::env::set_var(
        "DBUS_SESSION_BUS_ADDRESS",
        std::env::var("DBUS_SESSION_BUS_ADDRESS")
            .unwrap_or_else(|_| format!("unix:path=/run/user/{uid}/bus")),
    );
    let program = std::env::var("ETHER_INVOKED_AS").ok().unwrap_or_else(|| {
        std::env::args_os()
            .next()
            .and_then(|path| {
                Path::new(&path)
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
            })
            .unwrap_or_else(|| "ether".into())
    });
    let tail: Vec<String> = std::env::args().skip(1).collect();
    if program == "whisper" || program == "listen" {
        return Ok(crate::wireless::run_weave(
            &program,
            tail.first().map(String::as_str),
        ));
    }
    if program == "status" {
        return crate::status::run_report();
    }

    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error)
            if matches!(
                error.kind(),
                clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion
            ) =>
        {
            print!("{error}");
            return Ok(0);
        }
        Err(error) => return Err(error.to_string()),
    };
    match cli.command {
        None => crate::status::run_tui(),
        Some(Command::Net) => crate::status::run_net_diag(),
        Some(Command::Veil(args)) => Ok(crate::wireless::run_veil(
            &args.action,
            args.name.as_deref(),
        )),
        Some(Command::Bridge { quiet }) => Ok(crate::wireless::run_bridge(quiet)),
        Some(Command::Ap { action }) => Ok(crate::ap::run_ap(&action)),
        Some(Command::Speakers(args)) => crate::heos::run_speakers(
            &args.action,
            args.value.as_deref(),
            args.speaker.as_deref(),
            args.cached,
        ),
        Some(Command::Link(args)) => {
            crate::link::run_link(args.target.as_deref(), args.json, args.dry_run, args.quiet)
        }
        Some(Command::About) => {
            crate::status::run_about();
            Ok(0)
        }
        Some(Command::Status) => crate::status::run_report(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_command_names_are_kept() {
        assert!(Cli::try_parse_from(["ether", "net"]).is_ok());
        assert!(Cli::try_parse_from(["ether", "vpn", "on"]).is_ok());
        assert!(Cli::try_parse_from(["ether", "bridge", "--quiet"]).is_ok());
        assert!(Cli::try_parse_from(["ether", "ap", "status"]).is_ok());
        assert!(Cli::try_parse_from(["ether", "link", "wifi", "--dry-run"]).is_ok());
        assert!(Cli::try_parse_from(["ether", "speakers", "list", "--cached"]).is_ok());
    }

    #[test]
    fn link_json_and_quiet_options_parse() {
        let cli = Cli::try_parse_from(["ether", "link", "--json"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Command::Link(LinkArgs { json: true, .. }))
        ));
        assert!(Cli::try_parse_from(["ether", "link", "-q"]).is_ok());
    }
}
