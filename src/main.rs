mod agents;
mod app;
#[cfg(test)]
mod app_tests;
mod cli;
mod diff;
mod fonts;
mod git;
mod handoff;
mod highlight;
mod icons;
mod images;
mod ipc;
#[cfg(target_os = "macos")]
mod macos;
mod mcp;
mod review;
mod review_in;
mod settings;
mod shared;
mod shell;
#[cfg(test)]
mod testutil;
mod theme;
mod tui;
mod ui;
mod update;
mod widgets;
mod worker;

use std::process::ExitCode;

fn main() -> ExitCode {
    let initial_path = match cli::parse(std::env::args_os().skip(1)) {
        Ok(cli::Cmd::Window(path)) => path.map(|p| std::path::absolute(&p).unwrap_or(p)),
        Ok(cmd) => return cli::run(cmd),
        Err(e) => return cli::fail(&format!("{e} (see --help)")),
    };

    // Only one app: if it is already running, it shows the repository.
    let message = match &initial_path {
        Some(path) => ipc::Message::Open { path: path.clone(), quiet: false },
        None => ipc::Message::Activate,
    };
    if ipc::send(&message) {
        return ExitCode::SUCCESS;
    }

    #[cfg(windows)]
    leave_own_console();
    let result = eframe::run_native(
        "aftersight",
        eframe::NativeOptions { viewport: shell::viewport_builder(), ..Default::default() },
        Box::new(move |cc| Ok(Box::new(shell::Shell::new(cc, initial_path)))),
    );
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => cli::fail(&e.to_string()),
    }
}

/// The binary is a console program, so the commands and the terminal version can write to the
/// terminal they run in. Started from Explorer, Windows opens a console just for it, which would
/// stay open behind the window: it is closed when no other program shares it.
#[cfg(windows)]
fn leave_own_console() {
    use windows_sys::Win32::System::Console::{FreeConsole, GetConsoleProcessList};
    let mut processes = [0u32; 2];
    // SAFETY: the buffer is as long as the length passed.
    if unsafe { GetConsoleProcessList(processes.as_mut_ptr(), processes.len() as u32) } == 1 {
        // SAFETY: nothing of ours holds the console's handles past this point.
        unsafe { FreeConsole() };
    }
}
