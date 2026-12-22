use clap::{ArgGroup, Parser, Subcommand};
use faro::{
    daemon::Daemon,
    ipc::{Direction, FaroIpc, IpcCommand, Modifier, Style},
};

#[derive(Parser)]
#[command(version, about, long_about = None)]
#[command(propagate_version = true)]
struct Cli {
    /// With no command, opens Faro's settings window, starting the daemon
    /// first if it is not running.
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Run the switcher (normally started at login)
    Daemon,

    /// Open the switcher (the daemon must be running)
    #[command(group(ArgGroup::new("direction").args(["next", "previous"])))]
    Show {
        /// If the switcher is already open, select the next window
        #[arg(long)]
        next: bool,

        /// If the switcher is already open, select the previous window
        #[arg(long)]
        previous: bool,

        /// Keys that must stay held to keep the switcher open
        #[arg(long, value_enum, default_values_t = Daemon::DEFAULT_REQ_MODIFIER, value_delimiter = ',')]
        modifiers_held: Vec<Modifier>,

        /// Stay open after the modifiers are released; pick with Enter or a
        /// click, close with Escape
        #[arg(long, alias = "pinned", conflicts_with = "modifiers_held")]
        stay_open: bool,

        /// Layout for this opening; defaults to `style` in the config file
        #[arg(long, value_enum)]
        style: Option<Style>,
    },

    /// Close the switcher without switching windows
    Hide,

    /// Open the settings window (the faro-settings program)
    Settings,

    /// Bind Alt+Tab to Faro and start the daemon at login (the daemon does this
    /// on its first run)
    Bind,

    /// Give Alt+Tab back to COSMIC's switcher and stop starting at login
    Unbind,
}

/// Two workers are plenty for one socket, one Wayland connection and a few timers; the default
/// is one per core, each with its own stack and allocator arena.
fn main() {
    faro::memory::limit_arenas();
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(4)
        .enable_all()
        .build()
        .expect("could not start the async runtime")
        .block_on(run());
}

async fn run() {
    tracing_subscriber::fmt::init();
    let cli = Cli::parse();

    let Some(command) = &cli.command else {
        open_settings().await;
        return;
    };
    match command {
        Commands::Daemon => {
            tracing::debug!("requesting daemon start");
            if let Err(err) = Daemon::start().await {
                tracing::info!("Exiting: {}", err);
            }
        }
        Commands::Bind => match faro::setup::install() {
            Ok(report) if report.alt_tab_taken_by_other => {
                println!("Alt+Tab is bound to another program and was left alone. Faro starts at login.")
            }
            Ok(_) => println!("Alt+Tab opens Faro. Faro starts at login."),
            Err(err) => {
                eprintln!("faro bind: {err:#}");
                std::process::exit(1);
            }
        },
        Commands::Settings => open_settings().await,
        Commands::Unbind => {
            if let Err(err) = faro::setup::uninstall() {
                eprintln!("faro unbind: {err:#}");
                std::process::exit(1);
            }
        }
        Commands::Hide => {
            if let Err(err) = FaroIpc::send_command(IpcCommand::Hide).await {
                unreachable_daemon("hide", &err);
            }
        }
        Commands::Show {
            next,
            previous,
            modifiers_held,
            stay_open,
            style,
        } => {
            let direction = if *next {
                Some(Direction::Next)
            } else if *previous {
                Some(Direction::Previous)
            } else {
                None
            };

            tracing::debug!("Modifiers required to be held: {:?}", modifiers_held);

            match FaroIpc::send_command(IpcCommand::Show {
                direction,
                modifiers: if *stay_open { Vec::new() } else { modifiers_held.clone() },
                style: *style,
            })
            .await
            {
                Ok(response) => tracing::info!("{:?}", response),
                // The non-zero exit lets the Alt+Tab binding fall back to COSMIC's switcher.
                Err(err) => unreachable_daemon("show", &err),
            }
        }
    }
}

/// Ends `faro <command>` with an error when the daemon does not answer.
fn unreachable_daemon(command: &str, err: &impl std::fmt::Display) -> ! {
    tracing::warn!("Please check if the faro daemon is running. Error: {}", err);
    eprintln!("faro {command}: could not reach the daemon (is `faro daemon` running?): {err}");
    std::process::exit(1)
}

/// Opens the settings window, starting the daemon first if it does not
/// answer. A launcher's `XDG_ACTIVATION_TOKEN` is passed on so the window
/// takes focus.
async fn open_settings() {
    if FaroIpc::send_command(IpcCommand::Ping).await.is_err()
        && let Err(err) = faro::launch::spawn_program("faro", &["daemon"])
    {
        eprintln!("faro: could not start the daemon: {err:#}");
    }
    let token = std::env::var("XDG_ACTIVATION_TOKEN").ok();
    if let Err(err) = faro::launch::spawn_settings(token.as_deref()) {
        eprintln!("faro settings: {err:#}");
        std::process::exit(1);
    }
}
