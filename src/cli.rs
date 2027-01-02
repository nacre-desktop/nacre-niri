use std::path::PathBuf;

use clap::{Parser, Subcommand};
use clap_complete::Shell;
use niri_ipc::{Action, OutputAction};

use crate::utils::version;

#[derive(Parser)]
#[command(name = "lamella", version = version(), long_about = None)]
#[command(
    about = "A scrollable-tiling Wayland compositor with stacks of workspaces, based on niri"
)]
#[command(args_conflicts_with_subcommands = true)]
#[command(subcommand_value_name = "SUBCOMMAND")]
#[command(subcommand_help_heading = "Subcommands")]
pub struct Cli {
    /// Path to config file (default: `$XDG_CONFIG_HOME/lamella/config.kdl`, or niri's).
    ///
    /// This can also be set with the `NIRI_CONFIG` environment variable. If both are set, the
    /// command line argument takes precedence.
    #[arg(short, long)]
    pub config: Option<PathBuf>,
    /// Import environment globally to systemd and D-Bus, run D-Bus services.
    ///
    /// Set this flag in a systemd service started by your display manager, or when running
    /// manually as your main compositor instance. Do not set when running as a nested window, or
    /// on a TTY as your non-main compositor instance, to avoid messing up the global environment.
    #[arg(long)]
    pub session: bool,
    /// Command to run upon compositor startup.
    #[arg(last = true)]
    pub command: Vec<String>,

    #[command(subcommand)]
    pub subcommand: Option<Sub>,
}

#[derive(Subcommand)]
pub enum Sub {
    /// Communicate with the running Lamella instance.
    Msg {
        #[command(subcommand)]
        msg: Msg,
        /// Format output as JSON.
        #[arg(short, long)]
        json: bool,
        /// Print the IPC request as JSON instead of sending it.
        #[arg(long)]
        print_request: bool,
    },
    /// Validate the config file.
    Validate {
        /// Path to config file (default: `$XDG_CONFIG_HOME/lamella/config.kdl`, or niri's).
        ///
        /// This can also be set with the `NIRI_CONFIG` environment variable. If both are set, the
        /// command line argument takes precedence.
        #[arg(short, long)]
        config: Option<PathBuf>,
    },
    /// Cause a panic to check if the backtraces are good.
    Panic,
    /// Generate shell completions.
    Completions { shell: CompletionShell },
}

#[derive(Subcommand)]
pub enum Msg {
    /// List connected outputs.
    Outputs,
    /// List workspaces.
    Workspaces,
    /// List stacks.
    Stacks,
    /// List open windows.
    Windows,
    /// List open layer-shell surfaces.
    Layers,
    /// Get the configured keyboard layouts.
    KeyboardLayouts,
    /// Print information about the focused output.
    FocusedOutput,
    /// Print information about the focused window.
    FocusedWindow,
    /// Print information about the window under the pointer.
    WindowUnderCursor,
    /// Pick a window with the mouse and print information about it.
    PickWindow,
    /// Pick a color from the screen with the mouse.
    PickColor,
    /// Perform an action.
    Action {
        #[command(subcommand)]
        action: Action,
    },
    /// Change output configuration temporarily.
    ///
    /// The configuration is changed temporarily and not saved into the config file. If the output
    /// configuration subsequently changes in the config file, these temporary changes will be
    /// forgotten.
    Output {
        /// Output name.
        ///
        /// Run `niri msg outputs` to see the output names.
        #[arg()]
        output: String,
        /// Configuration to apply.
        #[command(subcommand)]
        action: OutputAction,
    },
    /// Start continuously receiving events from the compositor.
    EventStream {
        /// Include the Lamella stacks extension.
        #[arg(long)]
        stacks: bool,
    },
    /// Print the version of the running niri instance.
    Version,
    /// Print the active Nacre native capabilities.
    NacreCapabilities,
    /// Request an error from the running niri instance.
    RequestError,
    /// Print the overview state.
    OverviewState,
    /// List screencasts.
    Casts,
    /// Send a raw JSON request to the compositor, reading from stdin.
    RawRequest,
}

#[derive(Clone, Debug, clap::ValueEnum)]
pub enum CompletionShell {
    Bash,
    Elvish,
    Fish,
    PowerShell,
    Zsh,
    Nushell,
}

impl TryFrom<CompletionShell> for Shell {
    type Error = &'static str;

    fn try_from(shell: CompletionShell) -> Result<Self, Self::Error> {
        match shell {
            CompletionShell::Bash => Ok(Shell::Bash),
            CompletionShell::Elvish => Ok(Shell::Elvish),
            CompletionShell::Fish => Ok(Shell::Fish),
            CompletionShell::PowerShell => Ok(Shell::PowerShell),
            CompletionShell::Zsh => Ok(Shell::Zsh),
            CompletionShell::Nushell => Err("Nushell should be handled separately"),
        }
    }
}

#[cfg(test)]
mod stack_cli_tests {
    use clap::Parser;
    use niri_ipc::WorkspaceReferenceArg;

    use super::{Cli, Msg, Sub};

    /// Unoptimized clap code needs more stack than test threads have, though not more than the
    /// main thread has.
    fn try_parse_from<const N: usize>(args: [&'static str; N]) -> Result<Cli, clap::Error> {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(move || Cli::try_parse_from(args))
            .unwrap()
            .join()
            .unwrap()
    }

    #[test]
    fn stacks_msg_and_actions_parse() {
        assert!(matches!(
            try_parse_from(["niri", "msg", "stacks"])
                .unwrap()
                .subcommand,
            Some(Sub::Msg {
                msg: Msg::Stacks,
                ..
            })
        ));

        let Cli {
            subcommand:
                Some(Sub::Msg {
                    msg: Msg::Action { action },
                    ..
                }),
            ..
        } = try_parse_from(["niri", "msg", "action", "focus-stack", "2"]).unwrap()
        else {
            panic!("expected focus-stack action")
        };
        assert!(matches!(
            action,
            niri_ipc::Action::FocusStack {
                reference: WorkspaceReferenceArg::Index(2)
            }
        ));

        let Cli {
            subcommand:
                Some(Sub::Msg {
                    msg: Msg::Action { action },
                    ..
                }),
            ..
        } = try_parse_from(["niri", "msg", "action", "focus-stack", "work"]).unwrap()
        else {
            panic!("expected focus-stack action")
        };
        assert!(
            matches!(action, niri_ipc::Action::FocusStack { reference: WorkspaceReferenceArg::Name(name) } if name == "work")
        );

        let Cli {
            subcommand:
                Some(Sub::Msg {
                    msg: Msg::Action { action },
                    ..
                }),
            ..
        } = try_parse_from(["niri", "msg", "action", "create-stack"]).unwrap()
        else {
            panic!("expected create-stack action")
        };
        assert!(matches!(
            action,
            niri_ipc::Action::CreateStack { name: None }
        ));

        let Cli {
            subcommand:
                Some(Sub::Msg {
                    msg: Msg::Action { action },
                    ..
                }),
            ..
        } = try_parse_from(["niri", "msg", "action", "create-stack", "work"]).unwrap()
        else {
            panic!("expected create-stack action")
        };
        assert!(
            matches!(action, niri_ipc::Action::CreateStack { name: Some(name) } if name == "work")
        );

        let Cli {
            subcommand:
                Some(Sub::Msg {
                    msg: Msg::Action { action },
                    ..
                }),
            ..
        } = try_parse_from([
            "niri",
            "msg",
            "action",
            "set-stack-name",
            "work",
            "research",
        ])
        .unwrap()
        else {
            panic!("expected set-stack-name action")
        };
        assert!(matches!(
            action,
            niri_ipc::Action::SetStackName {
                reference: WorkspaceReferenceArg::Name(reference),
                name: Some(name)
            } if reference == "work" && name == "research"
        ));
    }

    #[test]
    fn nacre_capabilities_msg_parses() {
        assert!(matches!(
            try_parse_from(["niri", "msg", "nacre-capabilities"])
                .unwrap()
                .subcommand,
            Some(Sub::Msg {
                msg: Msg::NacreCapabilities,
                ..
            })
        ));
    }
}
