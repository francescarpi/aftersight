//! The command line: what to do with the arguments, and the commands without a window.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;

use crate::agents;
use crate::handoff::{Outcome, Review};
use crate::ipc::{self, Message};
use crate::mcp;
use crate::review_in::{self, ReviewIn};

const HELP: &str = "\
AfterSight: review the uncommitted changes of a git repository.

Usage:
  aftersight [PATH]            Open a repository (no path: the last one)
  aftersight tui [PATH]        Review it in the terminal (default: the current folder)
  aftersight review-in [window|terminal]
                               Where agents' review requests go: the app's window
                               (default) or the terminal, where you run aftersight tui
  aftersight wait [PATH]       Open it and wait until the reviewer ends the review
      -m, --message TEXT       What was done, shown to the reviewer
      --timeout SECONDS        Give up after this long
      --no-open                Do not open the app, only wait
  aftersight status [PATH]     Say how the review is going
  aftersight mcp               MCP server (stdio) for coding agents
  aftersight mcp install [AGENT...]
                               Add that server to your agents: asks which, or name
                               them (claude, opencode, codex, gemini, copilot, cursor, all)
  aftersight version            Say which version this is (also --version)
  aftersight --help

PATH is the repository or any folder in it; for wait and status, the current folder by
default. To open a folder called like a command, write ./wait.

Exit codes of wait and status: 0 approved (or no changes), 1 error, 2 the reviewer left
comments, 3 the review has not ended.
";

#[derive(Debug, PartialEq, Eq)]
pub enum Cmd {
    Window(Option<PathBuf>),
    /// The terminal version, on this repository.
    Tui(PathBuf),
    /// Say or change where agents' review requests go.
    ReviewIn(Option<ReviewIn>),
    Wait { path: PathBuf, message: Option<String>, timeout: Option<Duration>, open: bool },
    Status(PathBuf),
    Mcp,
    /// The agents named, or none to ask.
    McpInstall(Vec<String>),
    Help,
    Version,
}

pub fn parse(args: impl IntoIterator<Item = std::ffi::OsString>) -> Result<Cmd, String> {
    let mut args = args.into_iter();
    let Some(first) = args.next() else { return Ok(Cmd::Window(None)) };
    let name = first.to_string_lossy().into_owned();
    let cmd = match name.as_str() {
        "-h" | "--help" => Cmd::Help,
        "version" | "-V" | "--version" => Cmd::Version,
        "mcp" => match args.next() {
            None => Cmd::Mcp,
            Some(a) if a == "install" => Cmd::McpInstall(args.by_ref().map(|a| a.to_string_lossy().into_owned()).collect()),
            Some(a) => return Err(format!("unexpected argument: {}", a.to_string_lossy())),
        },
        "tui" => match args.next() {
            Some(a) if a.to_string_lossy().starts_with('-') => {
                return Err(format!("unexpected argument: {}", a.to_string_lossy()));
            }
            path => Cmd::Tui(path.map_or_else(|| ".".into(), PathBuf::from)),
        },
        "review-in" => match args.next() {
            None => Cmd::ReviewIn(None),
            Some(a) => {
                let name = a.to_string_lossy();
                Cmd::ReviewIn(Some(ReviewIn::parse(&name).ok_or(format!("review-in takes window or terminal, not {name}"))?))
            }
        },
        "wait" | "status" => {
            let (mut path, mut message, mut timeout, mut open) = (None, None, None, true);
            while let Some(arg) = args.next() {
                let text = arg.to_string_lossy().into_owned();
                let mut value = || args.next().ok_or(format!("{text} needs a value"));
                match text.as_str() {
                    "-m" | "--message" if name == "wait" => message = Some(value()?.to_string_lossy().into_owned()),
                    "--timeout" if name == "wait" => {
                        let secs = value()?.to_string_lossy().parse().map_err(|_| "--timeout needs a number of seconds")?;
                        timeout = Some(Duration::from_secs(secs));
                    }
                    "--no-open" if name == "wait" => open = false,
                    _ if text.starts_with('-') || path.is_some() => return Err(format!("unexpected argument: {text}")),
                    _ => path = Some(PathBuf::from(arg)),
                }
            }
            let path = path.unwrap_or_else(|| ".".into());
            if name == "wait" { Cmd::Wait { path, message, timeout, open } } else { Cmd::Status(path) }
        }
        _ if name.starts_with('-') => return Err(format!("unknown option: {name}")),
        _ => Cmd::Window(Some(first.into())),
    };
    match args.next() {
        Some(extra) => Err(format!("unexpected argument: {}", extra.to_string_lossy())),
        None => Ok(cmd),
    }
}

/// Runs a command without a window.
pub fn run(cmd: Cmd) -> ExitCode {
    let result = match cmd {
        Cmd::Wait { path, message, timeout, open } => wait(&path, message.as_deref(), timeout, open),
        Cmd::Status(path) => Review::of(&path).and_then(|r| r.status()).map(|status| {
            println!("{}", status.message());
            exit_code(status.outcome())
        }),
        Cmd::Mcp => {
            mcp::serve(std::io::stdin().lock(), std::io::stdout(), open_app);
            Ok(ExitCode::SUCCESS)
        }
        Cmd::Tui(path) => crate::tui::run(&path).map(|()| ExitCode::SUCCESS),
        Cmd::ReviewIn(None) => {
            println!("{}", ReviewIn::load().name());
            Ok(ExitCode::SUCCESS)
        }
        Cmd::ReviewIn(Some(place)) => place.save().map(|()| {
            println!("Agents' review requests now go to the {}.", place.name());
            ExitCode::SUCCESS
        }),
        Cmd::McpInstall(names) => agents::install(&names).map(|()| ExitCode::SUCCESS),
        Cmd::Version => {
            println!("aftersight {}", env!("CARGO_PKG_VERSION"));
            Ok(ExitCode::SUCCESS)
        }
        Cmd::Help | Cmd::Window(_) => {
            print!("{HELP}");
            Ok(ExitCode::SUCCESS)
        }
    };
    result.unwrap_or_else(|e| fail(&e))
}

pub fn fail(error: &str) -> ExitCode {
    eprintln!("aftersight: {error}");
    ExitCode::FAILURE
}

fn exit_code(outcome: Outcome) -> ExitCode {
    ExitCode::from(match outcome {
        Outcome::Approved | Outcome::NothingToReview => 0,
        Outcome::ChangesRequested => 2,
        Outcome::Pending => 3,
    })
}

fn wait(path: &Path, message: Option<&str>, timeout: Option<Duration>, open: bool) -> Result<ExitCode, String> {
    let review = Review::of(path)?;
    if review.status()?.outcome() == Outcome::Pending {
        review.request(Some(message.unwrap_or_default()))?;
        if open && ReviewIn::load() == ReviewIn::Terminal {
            eprintln!("Review it in a terminal: {}", review_in::tui_command(review.root()));
        } else if open && let Err(e) = open_app(review.root()) {
            eprintln!("aftersight: {e}; open the repository in AfterSight by hand");
        }
    }
    let status = review.wait(
        timeout,
        || false,
        |s| eprintln!("{} of {} files reviewed", s.reviewed(), s.files.len()),
    )?;
    if status.outcome() == Outcome::Pending {
        review.withdraw();
    }
    println!("{}", status.message());
    review.delivered(&status);
    Ok(exit_code(status.outcome()))
}

/// Show `root` in the running app, or start it. It does not take the focus from a window
/// that is already open.
pub fn open_app(root: &Path) -> Result<(), String> {
    if ipc::send(&Message::Open { path: root.to_owned(), quiet: true }) {
        return Ok(());
    }
    let exe = own_path().map_err(|e| format!("could not find the app: {e}"))?;
    let mut command = match bundle_of(&exe) {
        // Through the system, so it runs as the app and not as part of the agent.
        Some(bundle) => {
            let mut c = Command::new("open");
            c.arg("-n").arg("-a").arg(bundle).arg("--args").arg(root);
            c
        }
        None => {
            let mut c = Command::new(exe);
            c.arg(root);
            // Its own process group: it outlives the agent's command.
            #[cfg(unix)]
            std::os::unix::process::CommandExt::process_group(&mut c, 0);
            // On Windows: no console of its own, and none shared with the agent's command.
            #[cfg(windows)]
            {
                use windows_sys::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS};
                std::os::windows::process::CommandExt::creation_flags(&mut c, DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
            }
            c
        }
    };
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    command.spawn().map(drop).map_err(|e| format!("could not start the app: {e}"))
}

/// The path of this binary, as it was started but without doubled slashes or `.` (a PATH
/// entry ending in `/` gives `…/bin//aftersight`). Links are kept: that path is the user's.
pub fn own_path() -> std::io::Result<PathBuf> {
    std::env::current_exe().map(|exe| clean(&exe))
}

fn clean(path: &Path) -> PathBuf {
    path.components().collect()
}

/// `…/AfterSight.app` when `exe` is inside a macOS bundle.
pub fn bundle_of(exe: &Path) -> Option<&Path> {
    let bundle = exe.parent()?.parent()?.parent()?;
    (cfg!(target_os = "macos") && bundle.extension()? == "app").then_some(bundle)
}

#[cfg(test)]
mod tests {
    /// A PATH entry with a trailing slash gives `…/bin//aftersight`: that is the path agents
    /// would register.
    #[test]
    fn own_path_is_clean() {
        assert_eq!(clean(Path::new("/Users/me/.local/bin//aftersight")), Path::new("/Users/me/.local/bin/aftersight"));
        assert_eq!(clean(Path::new("/opt/./bin/aftersight")), Path::new("/opt/bin/aftersight"));
        // Links are not followed: the user picked that path.
        assert_eq!(clean(Path::new("/usr/local/bin/aftersight")), Path::new("/usr/local/bin/aftersight"));
    }

    use super::*;

    fn p(args: &[&str]) -> Result<Cmd, String> {
        parse(args.iter().map(Into::into))
    }

    #[test]
    fn arguments() {
        assert_eq!(p(&[]), Ok(Cmd::Window(None)));
        assert_eq!(p(&["/repo"]), Ok(Cmd::Window(Some("/repo".into()))));
        assert_eq!(p(&["./wait"]), Ok(Cmd::Window(Some("./wait".into()))));
        assert_eq!(p(&["tui"]), Ok(Cmd::Tui(".".into())));
        assert_eq!(p(&["tui", "/repo"]), Ok(Cmd::Tui("/repo".into())));
        assert!(p(&["tui", "--nope"]).is_err());
        assert!(p(&["tui", "/a", "/b"]).is_err());
        assert_eq!(p(&["review-in"]), Ok(Cmd::ReviewIn(None)));
        assert_eq!(p(&["review-in", "terminal"]), Ok(Cmd::ReviewIn(Some(ReviewIn::Terminal))));
        assert!(p(&["review-in", "tv"]).is_err());
        assert!(p(&["review-in", "window", "x"]).is_err());
        assert_eq!(p(&["status"]), Ok(Cmd::Status(".".into())));
        for version in ["version", "--version", "-V"] {
            assert_eq!(p(&[version]), Ok(Cmd::Version), "{version}");
        }
        assert!(p(&["version", "x"]).is_err());
        assert_eq!(
            p(&["wait", "-m", "Did x", "/repo", "--timeout", "5", "--no-open"]),
            Ok(Cmd::Wait {
                path: "/repo".into(),
                message: Some("Did x".into()),
                timeout: Some(Duration::from_secs(5)),
                open: false
            })
        );
        assert_eq!(p(&["mcp"]), Ok(Cmd::Mcp));
        assert_eq!(p(&["mcp", "install"]), Ok(Cmd::McpInstall(vec![])));
        assert_eq!(p(&["mcp", "install", "claude", "codex"]), Ok(Cmd::McpInstall(vec!["claude".into(), "codex".into()])));
        for bad in [&["mcp", "x"][..], &["--nope"], &["a", "b"], &["wait", "--timeout"], &["wait", "--timeout", "x"], &["status", "-m", "x"]] {
            assert!(p(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn finds_the_bundle() {
        let bundle = Path::new("/Applications/AfterSight.app");
        assert_eq!(bundle_of(&bundle.join("Contents/MacOS/aftersight")), Some(bundle));
        assert_eq!(bundle_of(Path::new("/x/target/debug/aftersight")), None);
    }
}
