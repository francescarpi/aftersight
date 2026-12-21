//! The windows: one per repository, all in this process. The first one is eframe's main
//! window; the others are egui viewports drawn in the same frame. Also what they share
//! (settings, fonts), the recent repositories and, on macOS, the menu bar.

use std::path::{Path, PathBuf};
use std::sync::mpsc;

use eframe::egui::{self, ViewportBuilder, ViewportCommand, ViewportId};

use crate::app::{App, Shared, ViewMode};
use crate::fonts::Fonts;
use crate::git;
use crate::ipc::{self, Message};
use crate::settings::Settings;
use crate::shared;
use crate::theme;
use crate::ui;
use crate::update::{self, State, Updates};

/// Keys in eframe's storage.
const VIEW_KEY: &str = "view";
const SIDEBAR_KEY: &str = "sidebar_open";
/// Repository of the last focused window, reopened on start when no path is given.
const LAST_REPO_KEY: &str = "last_repo";
/// Recently opened repositories, most recent first, one per line.
const RECENT_KEY: &str = "recent_repos";
/// Only written when closing to finish an update: the version before it, and the open
/// repositories (one per line), which the new version opens again.
const UPDATED_FROM_KEY: &str = "updated_from";
const REOPEN_KEY: &str = "reopen_repos";
/// Entries in File → Open Recent.
const MAX_RECENT: usize = 5;
/// How far a new window is moved from the one it was opened from.
const CASCADE: f32 = 28.0;

/// Builder shared by every window: size, icon and, on macOS, the content under a
/// transparent title bar.
pub fn viewport_builder() -> ViewportBuilder {
    let mut viewport = ViewportBuilder::default()
        .with_title("AfterSight")
        .with_inner_size([1440.0, 900.0])
        .with_min_inner_size([760.0, 420.0])
        .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).expect("valid icon png"));
    if ui::CUSTOM_TITLEBAR {
        viewport = viewport.with_fullsize_content_view(true).with_titlebar_shown(false).with_title_shown(false);
    }
    viewport
}

fn lines(text: &str) -> Vec<PathBuf> {
    text.lines().filter(|l| !l.is_empty()).map(PathBuf::from).collect()
}

/// A window is named after its repository.
fn window_title(app: &App) -> String {
    app.repo.as_ref().and_then(|r| r.file_name()).map_or("AfterSight".into(), |n| n.to_string_lossy().into_owned())
}

struct Window {
    id: ViewportId,
    app: App,
    /// Used when the window is created; egui ignores it afterwards.
    builder: ViewportBuilder,
    /// Title last sent to the OS (it names the window in the Window menu and Mission Control).
    title: String,
    /// Its view and sidebar when they were last saved for `aftersight tui` (or at the start):
    /// a change is saved once, when it is made.
    shared: (ViewMode, bool),
}

impl Window {
    fn new(id: ViewportId, app: App, builder: ViewportBuilder, title: String) -> Self {
        let shared = (app.view, app.sidebar_open);
        Window { id, app, builder, title, shared }
    }
}

pub struct Shell {
    /// `windows[0]` is the main window; there is always one.
    windows: Vec<Window>,
    shared: Shared,
    /// The settings in effect, to notice changes.
    applied: Option<Settings>,
    recent: Vec<PathBuf>,
    recent_changed: bool,
    focused: ViewportId,
    next_id: u64,
    /// What other launches and agents ask for.
    inbox: mpsc::Receiver<Message>,
    /// Closing to finish an update.
    restarting: bool,
    #[cfg(target_os = "macos")]
    menu: crate::macos::AppMenu,
}

impl Shell {
    pub fn new(cc: &eframe::CreationContext<'_>, initial_path: Option<PathBuf>) -> Self {
        let ctx = &cc.egui_ctx;
        let get = |key: &str| cc.storage.and_then(|s| s.get_string(key));
        // Shared with `aftersight tui`, which may have changed them since; else our own.
        let dir = eframe::storage_dir("aftersight");
        let either = |key: &str| dir.as_deref().and_then(|d| shared::get(d, key)).or_else(|| get(key));
        let view = either(shared::VIEW).and_then(|v| ViewMode::from_key(&v)).unwrap_or(ViewMode::Unified);
        let sidebar_open = either(shared::SIDEBAR_OPEN).is_none_or(|v| v != "false");
        let last_repo = get(LAST_REPO_KEY).map(PathBuf::from);
        let mut recent: Vec<PathBuf> =
            get(RECENT_KEY).map(|s| lines(&s)).unwrap_or_default();
        if recent.is_empty() {
            recent.extend(last_repo.clone());
        }

        let mut main = App::new(ctx, view, sidebar_open);
        // No path argument: reopen the last repository if it still exists, else ask.
        let mut reopen: Vec<PathBuf> = get(REOPEN_KEY).map(|s| lines(&s)).unwrap_or_default();
        reopen.retain(|p| p.is_dir());
        let last_repo = if reopen.is_empty() { last_repo } else { Some(reopen.remove(0)) };
        match (initial_path, last_repo.filter(|p| p.is_dir())) {
            (Some(path), _) => main.open(&path),
            (None, Some(last)) => {
                main.open(&last);
                if main.repo.is_none() {
                    // No longer a repository: ask, as on a first run.
                    main.error = None;
                    main.pick_on_start = true;
                }
            }
            (None, None) => main.pick_on_start = true,
        }

        let (tx, inbox) = mpsc::channel();
        let wake = ctx.clone();
        ipc::listen(move |message| {
            let _ = tx.send(message);
            wake.request_repaint();
        });

        let mut shell = Shell {
            windows: vec![Window::new(ViewportId::ROOT, main, viewport_builder(), String::new())],
            shared: Shared { settings: Settings::load(cc.storage), fonts: Fonts::new(ctx), updates: Updates::new(ctx) },
            applied: None,
            recent,
            recent_changed: true,
            focused: ViewportId::ROOT,
            next_id: 1,
            inbox,
            restarting: false,
            #[cfg(target_os = "macos")]
            menu: crate::macos::AppMenu::install(ctx),
        };
        shell.sync_settings(ctx);
        for path in reopen {
            shell.open_path(ctx, &path, 0);
        }
        if get(UPDATED_FROM_KEY).is_some_and(|v| !v.is_empty() && v != update::CURRENT) {
            shell.shared.updates.state = State::Updated;
        }
        shell
    }

    /// Index of the focused window (the main one if none is).
    fn focused_index(&self) -> usize {
        self.windows.iter().position(|w| w.id == self.focused).unwrap_or(0)
    }

    /// Opens `path` asked for from window `from`: brings forward the window that already
    /// shows it, uses `from` if it is still empty, or else opens a new window.
    fn open_path(&mut self, ctx: &egui::Context, path: &Path, from: usize) {
        let root = match git::repo_root(path) {
            Ok(root) => root,
            Err(e) => {
                self.windows[from].app.error = Some(format!("{} is not a git repository: {e}", path.display()));
                return;
            }
        };
        if let Some(w) = self.windows.iter().find(|w| w.app.repo.as_ref() == Some(&root)) {
            ctx.send_viewport_cmd_to(w.id, ViewportCommand::Focus);
            return;
        }
        if self.windows[from].app.repo.is_none() {
            self.windows[from].app.open(&root);
            return;
        }

        let opener = &self.windows[from];
        let mut app = App::new(ctx, opener.app.view, opener.app.sidebar_open);
        app.open(&root);
        // The title goes in the builder: a title command sent before the window exists is lost.
        let title = window_title(&app);
        let mut builder = viewport_builder().with_title(title.clone());
        // Same size as the window it comes from, a little down and to the right.
        let (outer, inner) = ctx.input_for(opener.id, |i| (i.viewport().outer_rect, i.viewport().inner_rect));
        if let Some(inner) = inner {
            builder = builder.with_inner_size(inner.size());
        }
        if let Some(outer) = outer {
            builder = builder.with_position(outer.min + egui::vec2(CASCADE, CASCADE));
        }
        let id = ViewportId::from_hash_of(("repo-window", self.next_id));
        self.next_id += 1;
        self.windows.push(Window::new(id, app, builder, title));
        self.focused = id;
    }

    /// Save for `aftersight tui` a view or sidebar just changed in a window.
    fn share_choices(&mut self) {
        let Some(w) = self.windows.iter_mut().find(|w| (w.app.view, w.app.sidebar_open) != w.shared) else { return };
        w.shared = (w.app.view, w.app.sidebar_open);
        let Some(dir) = eframe::storage_dir("aftersight") else { return };
        let sidebar_open = w.shared.1.to_string();
        let _ = shared::set(&dir, &[(shared::VIEW, w.shared.0.key()), (shared::SIDEBAR_OPEN, &sidebar_open)]);
    }

    /// Requests from other launches and from agents.
    fn handle_messages(&mut self, ctx: &egui::Context) {
        while let Ok(message) = self.inbox.try_recv() {
            let target = self.focused_index();
            match message {
                Message::Activate => ctx.send_viewport_cmd_to(self.windows[target].id, ViewportCommand::Focus),
                Message::Open { path, quiet } => {
                    let root = git::repo_root(&path).ok();
                    let shown = self.windows.iter_mut().find(|w| root.is_some() && w.app.repo == root);
                    if let Some(w) = shown.filter(|_| quiet) {
                        // The user may be in the middle of something else: no stealing focus.
                        let attention = ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational);
                        ctx.send_viewport_cmd_to(w.id, attention);
                        w.app.refresh();
                    } else {
                        self.open_path(ctx, &path, target);
                        // A hidden main window draws nothing, not even the new window.
                        ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::RequestPaintWhileHidden);
                    }
                }
            }
        }
    }

    fn add_recent(&mut self, repo: PathBuf) {
        self.recent.retain(|r| r != &repo);
        self.recent.insert(0, repo);
        self.recent.truncate(MAX_RECENT);
        self.recent_changed = true;
    }

    /// Menu bar picks (macOS).
    fn handle_menu(&mut self, ctx: &egui::Context) {
        #[cfg(target_os = "macos")]
        for action in self.menu.actions() {
            use crate::macos::MenuAction;
            let target = self.focused_index();
            match action {
                MenuAction::Open => self.windows[target].app.pick_folder(),
                MenuAction::OpenRecent(path) => self.open_path(ctx, &path, target),
                MenuAction::ClearRecent => {
                    self.recent.clear();
                    self.recent_changed = true;
                }
                MenuAction::Settings => self.windows[target].app.settings_open = true,
                MenuAction::CheckUpdates => {
                    // The answer shows there.
                    self.windows[target].app.settings_open = true;
                    self.shared.updates.check(true);
                }
            }
        }
        #[cfg(not(target_os = "macos"))]
        let _ = ctx;
    }

    /// Apply the settings if they changed (theme, sizes) and keep the fonts installed.
    fn sync_settings(&mut self, ctx: &egui::Context) {
        let settings = &self.shared.settings;
        if self.applied.as_ref() != Some(settings) {
            let previous = self.applied.take();
            theme::set_theme(&settings.theme);
            theme::set_sizes(settings.ui_size, settings.code_size);
            theme::apply(ctx);
            let restyle = previous.is_some_and(|p| p.theme != settings.theme || p.code_size != settings.code_size);
            if restyle {
                theme::bump_style();
                for w in &mut self.windows {
                    w.app.restyle();
                }
            }
            self.applied = Some(settings.clone());
            ctx.request_repaint();
        }
        self.shared.fonts.update(ctx, settings.ui_font.as_deref(), settings.code_font.as_deref());
    }

    /// Close the windows whose review an agent asked for, once the agent knows how it ended.
    fn close_finished(&mut self, ctx: &egui::Context) {
        for i in (0..self.windows.len()).rev() {
            if !std::mem::take(&mut self.windows[i].app.finished) {
                continue;
            }
            if i > 0 {
                let closed = self.windows.remove(i);
                if self.focused == closed.id {
                    self.focused = ViewportId::ROOT;
                }
            } else if self.windows.len() > 1 {
                self.close_main_window(ctx);
            } else {
                ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Close);
            }
            // The other windows only go away when the main one is drawn.
            ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::RequestPaintWhileHidden);
            ctx.request_repaint();
        }
    }

    /// Once an update is in place, close everything and open the new version, unless a
    /// comment is being written: then, when it is done.
    fn restart_if_updated(&mut self, ctx: &egui::Context) {
        let installed = matches!(self.shared.updates.state, State::Installed(_));
        if installed && !self.restarting && self.windows.iter().all(|w| w.app.comment.is_none()) {
            self.restarting = true;
            self.shared.updates.reopen_after_exit();
            ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Close);
            ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::RequestPaintWhileHidden);
        }
    }

    /// Closing the main window while others are open would quit eframe, so it takes over the
    /// next window instead (its repository, place and size), which then goes away.
    fn close_main_window(&mut self, ctx: &egui::Context) {
        let next = self.windows.remove(1);
        let (outer, inner) = ctx.input_for(next.id, |i| (i.viewport().outer_rect, i.viewport().inner_rect));
        if let Some(outer) = outer {
            ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::OuterPosition(outer.min));
        }
        if let Some(inner) = inner {
            ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::InnerSize(inner.size()));
        }
        let main = &mut self.windows[0];
        main.app = next.app;
        main.shared = next.shared;
        main.title.clear();
        self.focused = ViewportId::ROOT;
    }
}

impl eframe::App for Shell {
    /// Quitting (⌘Q too) closes every window: their agents get the comments so far. Not when
    /// restarting for an update, which opens them again.
    fn on_exit(&mut self) {
        if !self.restarting {
            for w in &mut self.windows {
                w.app.leave();
            }
        }
    }

    /// Called by eframe on exit (and every few seconds): what is kept between runs.
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        let focused = &self.windows[self.focused_index()].app;
        storage.set_string(VIEW_KEY, focused.view.key().to_owned());
        storage.set_string(SIDEBAR_KEY, focused.sidebar_open.to_string());
        let last = focused.repo.as_ref().or_else(|| self.windows.iter().find_map(|w| w.app.repo.as_ref()));
        if let Some(repo) = last {
            storage.set_string(LAST_REPO_KEY, repo.to_string_lossy().into_owned());
        }
        let recent: Vec<String> = self.recent.iter().map(|r| r.to_string_lossy().into_owned()).collect();
        storage.set_string(RECENT_KEY, recent.join("\n"));
        let (from, reopen) = if self.restarting {
            let open = self.windows.iter().filter_map(|w| w.app.repo.as_ref());
            (update::CURRENT, open.map(|r| r.to_string_lossy()).collect::<Vec<_>>().join("\n"))
        } else {
            ("", String::new())
        };
        storage.set_string(UPDATED_FROM_KEY, from.to_owned());
        storage.set_string(REOPEN_KEY, reopen);
        self.shared.settings.save(storage);
    }

    /// Runs before every `ui`, and also while the window is hidden, when `ui` does not.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_messages(ctx);
        for w in &mut self.windows {
            w.app.tick(ctx);
        }
        self.close_finished(ctx);
        self.shared.updates.tick(self.shared.settings.check_updates);
        self.restart_if_updated(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        #[cfg(target_os = "macos")]
        crate::macos::position_traffic_lights(
            ctx.zoom_factor(),
            egui::Rangef::new(0.0, ui::TOP_BAR_H),
            ui::TRAFFIC_LIGHTS_LEFT,
        );
        self.handle_menu(&ctx);

        // The main window.
        let main_close = ctx.input(|i| i.viewport().close_requested());
        if ctx.input(|i| i.viewport().focused) == Some(true) {
            self.focused = ViewportId::ROOT;
        }
        self.windows[0].app.frame(ui, &mut self.shared);

        // The other windows, each in its own native window.
        let mut closed = Vec::new();
        for w in self.windows.iter_mut().skip(1) {
            let (id, app, shared, focused) = (w.id, &mut w.app, &mut self.shared, &mut self.focused);
            ctx.show_viewport_immediate(id, w.builder.clone(), |ui, _class| {
                if ui.ctx().input(|i| i.viewport().focused) == Some(true) {
                    *focused = id;
                }
                if ui.ctx().input(|i| i.viewport().close_requested()) {
                    closed.push(id);
                }
                app.frame(ui, shared);
            });
        }
        for w in self.windows.iter_mut().filter(|w| closed.contains(&w.id)) {
            w.app.leave();
        }
        self.windows.retain(|w| !closed.contains(&w.id));
        if closed.contains(&self.focused) {
            self.focused = ViewportId::ROOT;
        }
        if main_close && !self.restarting {
            self.windows[0].app.leave();
        }
        if main_close && self.windows.len() > 1 && !self.restarting {
            ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::CancelClose);
            self.close_main_window(&ctx);
        }

        self.share_choices();

        // Repositories opened this frame: the recent list, and folders for new windows.
        for i in 0..self.windows.len() {
            for repo in std::mem::take(&mut self.windows[i].app.opened) {
                self.add_recent(repo);
            }
            for path in std::mem::take(&mut self.windows[i].app.open_elsewhere) {
                self.open_path(&ctx, &path, i);
            }
        }

        // Window titles: the repository name.
        for w in &mut self.windows {
            let title = window_title(&w.app);
            if w.title != title {
                ctx.send_viewport_cmd_to(w.id, ViewportCommand::Title(title.clone()));
                w.title = title;
            }
        }

        if self.recent_changed {
            self.recent_changed = false;
            #[cfg(target_os = "macos")]
            self.menu.set_recent(&self.recent);
        }
        self.sync_settings(&ctx);
    }
}
