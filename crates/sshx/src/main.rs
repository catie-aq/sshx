use std::path::PathBuf;
use std::process::ExitCode;

use ansi_term::Color::{Cyan, Fixed, Green, Yellow};
use anyhow::Result;
use clap::{Parser, Subcommand};
use sshx::{controller::Controller, runner::Runner, terminal::get_default_shell};
use tokio::signal;
use tracing::{error, warn};

// ---------------------------------------------------------------------------
// CLI definition
// ---------------------------------------------------------------------------

/// The offscreen browser (`--with-browser`, sshx-browser) is outside the
/// current feature set. Its code is kept: set this to true to bring it back.
const WITH_BROWSER_ENABLED: bool = false;

/// A secure web-based, collaborative terminal.
#[derive(Parser, Debug)]
#[clap(author, version = sshx::update::VERSION, about, long_about = None)]
struct Args {
    #[clap(subcommand)]
    command: Option<Commands>,

    /// Address of the remote sshx server.
    #[clap(long, global = true, default_value = env!("SSHX_DEFAULT_SERVER_URL"), env = "SSHX_SERVER")]
    server: String,

    // ---- Session options (used when no subcommand is given) ---------------

    /// Do not check the server for sshx updates in the background.
    #[clap(long, env = "SSHX_NO_AUTO_UPDATE")]
    no_auto_update: bool,

    /// Local shell command to run in the terminal.
    #[clap(long)]
    shell: Option<String>,

    /// Quiet mode — only prints the URL to stdout.
    #[clap(short, long)]
    quiet: bool,

    /// Session name displayed in the title (defaults to user@hostname).
    #[clap(long)]
    name: Option<String>,

    /// Custom session slug — sets the URL path to /s/<slug>.
    /// Must be 2–40 alphanumeric characters, hyphens, or underscores.
    /// Example: --slug plati  →  https://sshx.io/s/plati
    #[clap(long)]
    slug: Option<String>,

    /// Start under a new link. Otherwise the session comes back under the link
    /// saved in .sshx/link.json, so a URL handed out keeps working across restarts
    /// of sshx and of its server — and keeps giving access until this is used.
    #[clap(long)]
    new_link: bool,

    /// Enable read-only access mode — generates separate URLs for viewers
    /// and editors.
    #[clap(long)]
    enable_readers: bool,

    /// Folder opened by the embedded VS Code (default: current directory).
    #[clap(long)]
    workspace: Option<PathBuf>,

    /// No longer has any effect (workspace streaming was removed); kept so
    /// existing scripts keep working.
    #[clap(long, hide = true)]
    no_workspace: bool,

    /// No longer has any effect (Claude session tracking was removed); kept
    /// so existing scripts keep working.
    #[clap(long, hide = true)]
    no_claude_tracking: bool,

    /// Launch sshx-browser alongside this session, opening the given URL.
    /// Disabled (see `WITH_BROWSER_ENABLED`): accepted but ignored.
    #[clap(long, value_name = "URL", hide = true)]
    with_browser: Option<String>,

    /// Browser binary forwarded to sshx-browser's --browser flag.
    /// Disabled along with --with-browser.
    #[clap(long, value_name = "BIN", env = "SSHX_BROWSER", hide = true)]
    browser_bin: Option<String>,

    /// Path to the `openvscode-server` binary. When set, enables the IDE
    /// tunnel feature: browsers can access VS Code at `/ide/s/{session}/`.
    /// Overrides --ide auto-download.
    #[clap(long, value_name = "PATH", env = "SSHX_OPENVSCODE_BIN")]
    openvscode_bin: Option<PathBuf>,

    /// Enable the embedded VS Code IDE. Downloads OpenVSCode Server to
    /// ~/.sshx/openvscode-server/ on first use. Use --openvscode-bin to
    /// point to a custom binary instead.
    #[clap(long)]
    ide: bool,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Update sshx to the latest release published by the server.
    Update {
        /// Only check whether an update is available.
        #[clap(long)]
        check: bool,

        /// Reinstall the server's release even if it is not newer.
        #[clap(long)]
        force: bool,
    },
}

// ---------------------------------------------------------------------------
// Main entry point
// ---------------------------------------------------------------------------

fn main() -> ExitCode {
    let args = Args::parse();

    let default_level = if args.quiet { "error" } else { "info" };

    tracing_subscriber::fmt()
        .with_env_filter(std::env::var("RUST_LOG").unwrap_or(default_level.into()))
        .with_writer(std::io::stderr)
        .init();

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("failed to build tokio runtime");

    match runtime.block_on(run(args)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            error!("{err:?}");
            ExitCode::FAILURE
        }
    }
}

async fn run(args: Args) -> Result<()> {
    sshx::update::cleanup_old_exe();
    match args.command {
        Some(Commands::Update { check, force }) => run_update(&args.server, check, force).await,
        None => run_session(args).await,
    }
}

// ---------------------------------------------------------------------------
// `sshx update`
// ---------------------------------------------------------------------------

async fn run_update(server: &str, check: bool, force: bool) -> Result<()> {
    use sshx::update::{install, is_newer, latest_release, PLATFORM, VERSION};

    println!(
        "\n  {} {}  {}\n",
        Green.bold().paint("sshx"),
        Green.paint(format!("v{VERSION}")),
        Fixed(8).paint(PLATFORM),
    );

    let Some(release) = latest_release(server).await? else {
        anyhow::bail!("{server} does not publish an sshx release for {PLATFORM}");
    };

    if !force && !is_newer(&release.version, VERSION) {
        println!(
            "  {}  Already up to date (latest: v{})\n",
            Green.paint("✓"),
            release.version,
        );
        return Ok(());
    }

    if check {
        println!(
            "  {}  Update available: v{}  (run `sshx update`)\n",
            Yellow.paint("ℹ"),
            release.version,
        );
        return Ok(());
    }

    println!(
        "  {}  Downloading v{} from {}…",
        Green.paint("➜"),
        release.version,
        Fixed(8).paint(server),
    );
    let exe = install(server, &release).await?;
    println!(
        "  {}  Updated {} to v{}\n",
        Green.paint("✓"),
        Cyan.paint(exe.display().to_string()),
        release.version,
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// `sshx` (default session)
// ---------------------------------------------------------------------------

fn print_greeting(shell: &str, controller: &Controller) {
    let version_str = format!("v{}", sshx::update::VERSION);
    if let Some(write_url) = controller.write_url() {
        println!(
            r#"
  {sshx} {version}

  {arr}  Read-only link: {link_v}
  {arr}  Writable link:  {link_e}
  {arr}  Shell:          {shell_v}
"#,
            sshx = Green.bold().paint("sshx"),
            version = Green.paint(&version_str),
            arr = Green.paint("➜"),
            link_v = Cyan.underline().paint(controller.url()),
            link_e = Cyan.underline().paint(write_url),
            shell_v = Fixed(8).paint(shell),
        );
    } else {
        println!(
            r#"
  {sshx} {version}

  {arr}  Link:  {link_v}
  {arr}  Shell: {shell_v}
"#,
            sshx = Green.bold().paint("sshx"),
            version = Green.paint(&version_str),
            arr = Green.paint("➜"),
            link_v = Cyan.underline().paint(controller.url()),
            shell_v = Fixed(8).paint(shell),
        );
    }
}

async fn run_session(args: Args) -> Result<()> {
    if args.with_browser.is_some() && !WITH_BROWSER_ENABLED {
        warn!("--with-browser is disabled in this version and was ignored");
    }

    let shell = match args.shell {
        Some(shell) => shell,
        None => get_default_shell().await,
    };

    let name = args.name.unwrap_or_else(|| {
        let mut name = whoami::username();
        if let Ok(host) = whoami::fallible::hostname() {
            let host = host.split('.').next().unwrap_or(&host);
            name += "@";
            name += host;
        }
        name
    });

    let runner = Runner::Shell(shell.clone());
    let workspace_root = args
        .workspace
        .clone()
        .or_else(|| std::env::current_dir().ok());

    // Resolve the OpenVSCode Server binary path.
    let openvscode_bin = if let Some(bin) = args.openvscode_bin.clone() {
        // Explicit override — use as-is.
        Some(bin)
    } else if args.ide {
        // Auto-download / verify.
        let path = sshx::openvscode::ensure_binary().await?;
        Some(path)
    } else {
        None
    };

    let session_dir = std::path::PathBuf::from(sshx::controller::SESSION_DIR);
    if args.new_link {
        sshx::session_file::forget_link(&session_dir)?;
    }

    let mut controller =
        Controller::new(
            &args.server,
            &name,
            runner,
            args.enable_readers,
            Some(session_dir),
            openvscode_bin,
            workspace_root,
            args.slug,
        )
        .await?;

    if args.quiet {
        if let Some(write_url) = controller.write_url() {
            println!("{}", write_url);
        } else {
            println!("{}", controller.url());
        }
    } else {
        print_greeting(&shell, &controller);
    }

    if !args.no_auto_update {
        let server = args.server.clone();
        let quiet = args.quiet;
        tokio::spawn(async move {
            match sshx::update::auto_update(&server).await {
                Ok(Some(version)) if !quiet => println!(
                    "  {}  sshx updated to v{version} (applies on next launch)\n",
                    Green.paint("➜"),
                ),
                Ok(_) => {}
                Err(err) => warn!("automatic update failed: {err:#}"),
            }
        });
    }

    // Spawn sshx-browser if requested.
    let mut browser_child = if let Some(browser_url) = args.with_browser.as_ref().filter(|_| WITH_BROWSER_ENABLED) {
        match spawn_sshx_browser(&args.server, controller.name(), controller.token(), browser_url, args.browser_bin.as_deref()) {
            Ok(child) => {
                if !args.quiet {
                    println!("  {}  sshx-browser launched (pid {})\n", Green.paint("➜"), child.id());
                }
                Some(child)
            }
            Err(err) => {
                warn!("failed to spawn sshx-browser: {err:#}");
                None
            }
        }
    } else {
        None
    };

    let exit_signal = signal::ctrl_c();
    tokio::pin!(exit_signal);
    tokio::select! {
        _ = controller.run() => unreachable!(),
        Ok(()) = &mut exit_signal => (),
    };
    controller.close().await?;

    if let Some(ref mut child) = browser_child {
        child.kill().ok();
    }

    Ok(())
}

/// Find and launch `sshx-browser` with the session credentials pre-filled.
///
/// Looks for `sshx-browser` next to the running `sshx` binary first, then
/// falls back to the PATH.
fn spawn_sshx_browser(
    server: &str,
    session: &str,
    token: &str,
    url: &str,
    browser_bin: Option<&str>,
) -> Result<std::process::Child> {
    // Prefer a sibling binary (useful when both are installed in the same dir).
    let browser_exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|dir| dir.join("sshx-browser")))
        .filter(|p| p.exists())
        .map(|p| p.into_os_string())
        .unwrap_or_else(|| std::ffi::OsString::from("sshx-browser"));

    let mut cmd = std::process::Command::new(&browser_exe);
    cmd.arg("--server").arg(server)
        .arg("--session").arg(session)
        .arg("--token").arg(token)
        .arg("--url").arg(url);

    if let Some(bin) = browser_bin {
        cmd.arg("--browser").arg(bin);
    }

    cmd.spawn().map_err(|e| anyhow::anyhow!("could not start sshx-browser ({browser_exe:?}): {e}"))
}
