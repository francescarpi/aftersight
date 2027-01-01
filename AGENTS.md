# AGENTS.md

**AfterSight** (formerly "what-ia-did"; binary `aftersight`): desktop app in Rust that shows the git diff of a repository: which files changed and the
diff of each one. Built in small iterations.

## Language

**Everything in the project is in English**: UI text, code, identifiers, comments, docs
(this file included) and commit messages — even when the conversation with the user is in
Spanish.

## How to work

```sh
cargo run -- /path/to/repo   # open that repo (any subfolder works)
cargo run                    # no path: reopens the last repository, or asks for one
cargo run -- --help          # the commands without a window (wait, status, mcp, tui, review-in, version)
cargo run -- tui [PATH]      # the terminal version (default: the current folder)
cargo test                   # all tests (unit, git, headless UI)
cargo test -q time_load -- --ignored --nocapture   # times git / parsing / highlighting
scripts/bundle-macos.sh      # builds target/bundle/AfterSight.app (--install, --sign)
scripts/release.sh 0.8.0     # starts a release: version, commit, tag (--dry-run to try it)
scripts/package-macos.sh 0.8.0   # the release's signed zips on this Mac (--notarize too)
```

- A change users will notice gets a line under *Unreleased* in `CHANGELOG.md`, in the same commit.
- Commit messages: no `Co-Authored-By` trailer (or any other AI attribution).
- The global pre-commit hook asks to confirm the author; it is already approved in this
  repo (`.git/.name_and_email_approved`).
- **Tests** (`cargo test`, under a second):
  - Unit tests next to the code: `diff.rs` (parser, changed words, rows, folds), `review.rs`,
    `highlight.rs` (language detection), `git.rs` (parsing git output).
  - Git tests in `git.rs` run against throwaway repositories (`testutil::TempRepo`: a temp
    folder, fixed identity, the user's hooks skipped): status, diff per scope, untracked /
    renamed / deleted files, `new_side`, repositories without commits.
  - `app_tests.rs` runs a whole window with no screen: egui draws frames in memory
    (`Context::run_ui`, outputs dropped with `drop_without_applying_deltas`) and the real
    background threads load a temp repository. It walks every file in every view and scope,
    expands folds, moves between files, and changes the selection mid-frame (a past panic).
  - `tui/tests.rs` does the same for the terminal version, drawing into ratatui's `TestBackend`.
  - A bug fix comes with a test that fails without it.
- Before calling something done: `cargo build` with no warnings, `cargo test` green and, if
  the UI changed, run it and look at it (screenshot).

## Layout

| File | What it does |
|---|---|
| `src/main.rs` | Startup: runs a command, hands over to the running app, or starts eframe. |
| `src/cli.rs` | Command line: arguments, `wait`, `status`, `tui`, starting the app for an agent. |
| `src/tui/` | Terminal version (`aftersight tui`) with ratatui: `mod.rs` (event loop, keys, mouse, line cursor), `draw.rs` (drawing, comment panels), `editor.rs` (the comment's text box; has tests), `tests.rs` (drawn into a `TestBackend`). |
| `src/handoff.rs` | The conversation with a waiting agent: request, comments, outcome, the wait loop. Has tests. |
| `src/ipc.rs` | Local socket to the running app ("show this repository"). Has tests. |
| `src/mcp.rs` | MCP server over stdio (`aftersight mcp`). Has tests. |
| `src/shared.rs` | The diff view and the reduced sidebar, shared by the window and the terminal at start. Has tests. |
| `src/review_in.rs` | Where agents' review requests go (window or terminal): the user's choice, in its own file. Has tests. |
| `src/agents.rs` | `aftersight mcp install`: adds that server to the installed agents. Has tests. |
| `src/shell.rs` | The windows (one per repository), what they share (settings, fonts), recent repositories, persistence. |
| `src/app.rs` | One window's state and non-drawing logic: selection, scope, diff cache, folds, shortcuts. |
| `src/macos.rs` | macOS only: native menu bar (`muda`) and the traffic lights of every window. |
| `src/worker.rs` | Background threads: repository status and diff loading/highlighting. |
| `src/git.rs` | Calls to the `git` CLI: status, numstat, branch, last commit, diff of one file. |
| `src/review.rs` | "Reviewed" marks: fingerprints, invalidation and persistence. Has tests. |
| `src/diff.rs` | Unified diff parser → hunks, lines, changed words and rows for the unified / side-by-side views. Has tests. |
| `src/images.rs` | Both versions of a changed picture, decoded (`image` crate) on the diff thread. Has tests. |
| `src/highlight.rs` | Syntax highlighting with syntect and our own theme; language detection. Has tests. |
| `src/theme.rs` | Themes (one `Palette` each, with syntax colors), font sizes and egui style. |
| `src/settings.rs` | User settings (theme, fonts, sizes) and their persistence. |
| `src/fonts.rs` | Built-in fonts plus installed ones (listed with `fontdb`), installed in egui. |
| `src/update.rs` | Updates of the installed app: look for a release, download, check, replace, restart. Has tests. |
| `src/testutil.rs`, `src/app_tests.rs` | Tests only: temp git repositories, and headless tests of a whole window. |
| `src/widgets.rs`, `src/icons.rs` | Buttons, segmented control, status badges, +/− bars, hand-drawn icons. |
| `src/ui/` | Views: `mod.rs` (top and status bars), `sidebar.rs`, `diff_view.rs`, `image_view.rs` (pictures before and after), `handoff.rs` (agent bar, comment panel), `update.rs` (update notice), `settings.rs` (⌘, panel). |
| `design/` | Visual reference (`ui-proposal-v1.png`, `logo-proposal-v1.png`, `settings-proposal-v1.png` and their HTML sources), the app icon source `icon.svg` and the source of the explainer video, `explainer.py`. |
| `docs/screenshot.png` | README screenshot: a demo repo, taken with `screencapture -o -l <window id>` at 1440×900 pt, running with `HOME` pointed at a scratch folder (path shows as `~/…`, own settings). |
| `docs/screenshot-tui.png` | README screenshot of `aftersight tui` on the same demo: Rex's `rex capture --format=html` of the screen, framed with Fira Code and rendered at 2× by headless Chrome. |
| `docs/explainer.mp4`, `docs/explainer.gif`, `docs/explainer.png` | The review flow with an agent, hand-drawn (and a poster frame with a play button). Made with `design/explainer.py`. The README shows the GIF (it plays by itself, in a loop), made from the video with `ffmpeg -i docs/explainer.mp4 -vf "fps=12,scale=960:-1:flags=lanczos,split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=5:diff_mode=rectangle" docs/explainer.gif`: make it again after changing the video. |
| `assets/icon.png` | Window / Dock icon (1024 px, rendered from `design/icon.svg`); also the source of the `.icns`. |
| `scripts/bundle-macos.sh` | Builds the macOS `.app`: release binary, `.icns`, `Info.plist`, signature. |
| `scripts/release.sh` | Starts a release on the maintainer's Mac: checks, version, tests, commit, tag, push. |
| `scripts/package-macos.sh` | The release's two zips: app and binary signed, optionally notarized (API key or keychain profile). |
| `scripts/package-linux.sh` | The release's Linux tarball for the machine it runs on (`x86_64` or `arm64`): binary and license. |
| `scripts/package-windows.sh` | The same for Windows, a zip, in Git Bash. |
| `scripts/release-notes.sh` | A section of `CHANGELOG.md`, as release notes. |
| `.github/workflows/` | `ci.yml` (build with warnings as errors and test on macOS, and Linux and Windows on x86_64 / ARM, on every push to main and pull request) `release.yml` (on a `v*` tag: test, sign and notarize, draft release) and `homebrew.yml` (when a release is published, asks `francescarpi/homebrew-tap` to update its cask; needs the `HOMEBREW_TAP_TOKEN` secret). |
| `CHANGELOG.md` | What changed in each version; its *Unreleased* section becomes the next release notes. |
| `assets/fonts/` | Inter and Fira Code (variable fonts) with their OFL licenses; embedded in the binary. |

## Decisions

### Stack
- **GUI: eframe/egui** (0.38). Same as SolidCraft (which vendors its own egui 0.37). The 0.38
  API uses `App::ui(&mut self, ui, frame)` and `egui::Panel::{top,left,…}.show(ui, …)`.
- **Renderer: wgpu** (eframe's default; Metal/DX12/Vulkan). Not `glow` (OpenGL is deprecated
  on macOS).
- **Folder dialog: `rfd`** (native on each platform), always the **async** one
  (`AsyncFileDialog`, awaited with `pollster` on a helper thread; a sheet on macOS). The
  blocking `FileDialog` runs a nested modal loop inside the winit event handler, and quitting
  while it is open aborts the process (winit: "tried to handle event while another event is
  currently being handled").
- **Git through the `git` CLI**, not `git2`/`gix`: no native dependencies to build, and the
  output is exactly what the user sees in a terminal. Requirement: `git` installed.
- **Syntax highlighting: `syntect` with `default-fancy`** (pure-Rust regex, no oniguruma).
  Syntaxes come from `two-face` (bat's set, ~200 languages; syntect's own defaults lack
  TypeScript, TOML, Dockerfile…). A file's syntax is found by extension (any case), then by
  file name (`Dockerfile`, `Makefile`), then by its first line (shebang) when the diff shows
  line 1. Languages bat lacks get our own `.sublime-syntax` in `assets/syntaxes/`, built on
  bat's (Astro: TypeScript frontmatter, HTML, TSX expressions), listed in `OWN_SYNTAXES`; the
  set holding them is built only when such a file shows up (rebuilding it takes ~250 ms). Own theme in `highlight.rs` with the proposal's palette. Diffs over 5,000 lines are not
  highlighted.
- **Dependencies are optimized in debug builds too** (`[profile.dev.package."*"] opt-level = 3`):
  without it syntect takes 150–370 ms per file; with it, 15–40 ms.

### Performance
- **The UI thread never runs git nor highlights code.** `worker.rs` has two threads: one reads
  the repository status, the other loads, parses and highlights diffs. They send events over
  a channel and request a repaint.
- On the diff thread the selected file always goes first, and a new selection drops older
  pending ones (pressing `n` ten times does not queue ten loads).
- **Cache of highlighted diffs** per (file, scope) in `app.rs`: going back to a file is
  instant. It is still re-requested in the background and only replaced if the hash of the
  `git diff` output changed.
- **Prefetch** of the 2 files before and after the selection.
- Each file's scroll position is remembered.
- "Loading…" only shows if loading takes over 150 ms, to avoid flicker.

### Behavior
- The path can be passed as an argument. Without one, the last opened repository is reopened
  (`last_repo` in eframe's storage) if the folder still exists and is still a repository;
  otherwise a folder is asked for on start. It is resolved to the repository root
  (`git rev-parse --show-toplevel`).
- **One window per repository**, all in one process (one Dock icon). `shell.rs` keeps the
  windows: the first is eframe's main window, the others are egui *immediate* viewports
  drawn in the same frame (each with its own `App`: repository, selection, background
  threads). Opening a repository (File → Open…, ⌘O, the "Open repo" button, Open Recent)
  uses the current window if it is still empty, brings forward the window that already shows
  it, or else opens a new window (same size, cascaded 28 pt). Settings and fonts are shared
  (`app::Shared`), so a change applies to every window.
- Closing the main window while others are open would quit eframe, so the close is
  cancelled and the main window takes over the next window (repository, position, size).
  Closing the last window quits.
- egui widget state is keyed by ids derived from each viewport's root `Ui`, so windows do
  not share scroll offsets or panel sizes. A title sent with `ViewportCommand::Title` before
  the window exists is lost: new windows get theirs in the `ViewportBuilder`.
- **Menu bar (macOS)**: AfterSight (About, Check for Updates…, Settings… ⌘,, Hide, Quit), File (Open… ⌘O, Open
  Recent with the last 5 repositories and Clear Menu, Close Window ⌘W) and Window (macOS
  lists the open windows there). Made with `muda` (no GTK: macOS only); menu clicks arrive
  through a channel and wake egui up. Menu shortcuts never reach egui, so ⌘O and ⌘, are
  handled by the menu on macOS and by `handle_keys` elsewhere. There is no Edit menu on
  purpose: its ⌘C/⌘V items would take those keys from egui's text fields.
- eframe positions the traffic lights only for the main window, so `macos.rs` does it for
  every `WinitWindow` each frame (same code as eframe's, applied to all windows).
- Three scopes (sidebar tabs):
  - **All**: working tree against `HEAD` (or against the empty tree if there are no commits yet).
  - **Staged**: `git diff --cached`.
  - **Unstaged**: working tree against the index, plus untracked files.
- Untracked files show as fully added (`git diff --no-index /dev/null <f>`).
- **Auto-refresh every 2 s** (`REFRESH_EVERY` in `app.rs`), by polling, in the background. If
  the selected file's diff did not change, it is not re-parsed and the scroll is kept.
- If the selected file disappears, the first visible one gets selected.
- **Settings kept between runs** use eframe's `persistence` feature (`App::save` in `app.rs`,
  stored in eframe's `app.ron`: `~/Library/Application Support/aftersight/` on macOS). For now:
  the diff view mode and whether the sidebar is reduced (also shared, below), the last repository (the focused window's),
  the recent repositories (`recent_repos`) and the settings below. eframe also restores the
  window size and position.
- **The diff view and the reduced sidebar are shared with `aftersight tui`**, at start only (no
  live sync): `shared.rs`, the file `shared.json` next to eframe's storage (not in `app.ron`,
  which the app writes whole). Both read it when they start and write it when the choice is
  made (the window: `Shell::share_choices`, after each frame, comparing each window's with
  `Window::shared`), never otherwise. Before it exists, the values kept by older versions
  (`app.ron`, `tui.json`) are used.
- Shortcuts: `⌘R` refresh, `⌘O` open, `⌘P` filter, `⌘,` settings, `n/p` (or `Ctrl+N/P`) file, `j/k` (or
  up/down arrows) and `h/l` (or left/right arrows) scroll, `Space` reviewed, `Shift+A` all reviewed, `⌘S` reduce or expand the sidebar, `Shift+K/J` more lines above / below the hunk, `c` comment on the file, `Shift+C` on the whole change, `⌘⇧Enter` close and notify the agent, `v` toggle view, `Esc` leaves the filter or closes what is open, and otherwise closes the window. On Windows/Linux `⌘` is `Ctrl`;
  `Ctrl+N/P` is the real Control key on every platform.

### Settings (⌘, or the gear button)
- A modal panel over the app (`ui/settings.rs`); every change applies instantly and is saved.
  The font list opens inside the panel (not a floating popup) so Esc and clicks stay simple:
  Esc closes the list first, then the panel. While it is open the plain-key shortcuts are off.
- **Themes**: AfterSight Dark (default) and Light, Dracula, Nord, Catppuccin (Latte, Frappé,
  Macchiato, Mocha), Solarized and Gruvbox (Dark and Light), Tokyo Night, One Dark, High Contrast
  and Amber Phosphor, shown 4 per row in a box two rows tall that scrolls, opened at the current
  one. A test checks their contrast. The panel body scrolls when the window is short.
  Each is a `Palette` in `theme.rs` written as base colors; the tinted ones (added/deleted
  backgrounds, hunk header…) are derived, with stronger tints on light themes.
- The palette and sizes are process-wide atomics read with `pal()`, `ui_font()`, `mono()`,
  `code()` and `row_h()`, so the highlighting thread uses them too. Never hard-code a color:
  add it to `Palette`. `pal().tint(a)` is a faint overlay (white on dark, black on light).
- Highlighted diffs bake colors and code size in. `theme::style_gen()` is bumped when either
  changes; diffs highlighted with an older generation are loaded again when shown (the
  cache is not cleared, so the old one stays on screen until the new one arrives).
- **Fonts**: any installed font (only monospaced ones for code), listed in the background
  with `fontdb`; a font file is read only when chosen or drawn in the list. Inter / Fira Code
  stay as defaults and as fallbacks behind the chosen font. Fonts egui cannot draw are
  skipped (`fonts::usable`: some report 0 units per em, which makes egui panic). Until the
  list is ready (a moment after start) a chosen system font shows as the built-in one.
- **Sizes**: interface and code separately, 10–22 px in 0.5 steps. Code size also scales
  the row height and the gutter widths.

### Reviewed files
- Every changed file can be marked as **reviewed**: `Space`, the "Reviewed" button in the file
  header, or the round check box on each sidebar row. Marking the selected file (any of the
  three ways) selects the next file still to review (or the previous one if it was the last).
  Marking another file from the sidebar leaves the selection alone.
- **All at once** (`App::mark_all_reviewed`): `Shift+A`, or the check box of the TO REVIEW section.
  Only the files in the list (scope and filter, folded folders too), never one out of sight. It
  ends nothing by itself, like reviewing the last file.
- The sidebar splits files into **TO REVIEW** and **REVIEWED** sections (each with its own
  folder tree, both collapsible), with an "N of M reviewed" progress bar above. `n/p` follows
  that order, so pending files come first.
- **Reduced sidebar** (`App::sidebar_open`, `strip` in `sidebar.rs`): a ring with the progress of the
  scope and a mark per file (badge to review, tick reviewed) in the order `n/p` follow. `⌘P`
  expands it, because the filter is there.
- A mark stores the file's **fingerprint**: hash of the file's blob in the base commit
  (`git diff --raw`) plus its current content (size + mtime above 16 MB). If the fingerprint
  changes, the mark is dropped and the file goes back to TO REVIEW with an amber "changed
  since review" dot. Marks of files that are no longer changed are dropped too.
- Marks are per file, not per scope, and are saved in `<git dir>/aftersight/reviewed`
  (inside `.git`, so the working tree stays clean). The "changed since review" flag is kept in
  memory only.

### Coding agents
- Flow: the agent asks for a review (`request_review`, or `aftersight wait`) and waits; the
  user reviews, leaving comments on the way, and **ends the review with "Close and notify
  agent"** whenever they want. The agent gets the comments, all together, and starts another
  round; without comments (every file reviewed), it is told to suggest a commit.
  **Agents have no way to mark files as reviewed**: never add one.
- **State is in files** in `<git dir>/aftersight/` (listed at the top of `handoff.rs`), so the
  agent's side works with or without the app. It reads the marks but never writes them. The
  fingerprints use the standard library's `DefaultHasher`: the app and the command line must be
  the same binary (they are), or builds with the same Rust version.
- **Only the user ends a review** (`App::end_review`: the button in the agent bar, `⌘⇧Enter`; `F`
  or a click in the terminal); reviewing the last file does nothing by itself. It needs a comment
  or every file reviewed (`can_end_review`), and closes the window at once: the result is in
  files, so it does not wait for the agent, nor need one waiting (the next one gets it).
- "Approved" = the review was ended with every file in the All scope reviewed and no comments:
  `approved.json` keeps every file's fingerprint and only counts for exactly those changes. A new
  comment or unmarking a file removes it; delivering it does not, so asking again gives the same.
- Until then comments are drafts that can be edited. When they are sent, their files go back to
  pending. They are removed only after the reply has been written, so an agent that dies does
  not lose them.
- **Closing any other way ends the review too, with an agent waiting** (`App::leave`: a window
  closed, ⌘Q, quitting the terminal; not a restart for an update). The comment being written is
  kept and goes with the rest; the agent is told which files were not reviewed. Without an agent
  waiting, comments stay drafts.
- **Comments** are on lines, on a file or on the whole change (empty path), one per place
  (`Comment::same_place`). Line comments are made in the diff's gutter (`LineComments` in
  `diff_view.rs`): the `+` of a line, or a drag over the numbers, on one side of the diff;
  unchanged lines count as the new side. They keep the text of their lines, which is quoted to
  the agent and used to move them when the file changes (`Lines::follow`, only with the All
  scope's diff: its numbers are the ones the agent sees). A comment whose code is gone has no
  mark in the diff, only its entry in the bar's list; it must stay reachable, because
  it is sent with the rest. A comment on the whole change sends no file back to pending.
- **`Esc` with nothing open closes** (`App::close`; in the terminal, `Tui::key`): with comments it is
  `end_review`, even with no agent waiting; without them it closes like any other way. In the
  window it does nothing else while something has the focus, a popup is open or a mouse button is
  down, nor when the key repeats. egui drops the focus on `Esc` before `handle_keys` runs, hence
  `App::had_focus`.
- `App::finished` tells the frontend to close (`Shell::close_finished`; the last window quits the
  app). The repository is polled in `App::tick`, called from `Shell::logic`, because the window
  may be hidden.
- A request not renewed for 60 s is from an agent that is gone; the bar disappears.
- **The socket is only for "show this repository"**: next to eframe's storage, `app.sock`
  (`app-debug.sock` in debug builds, so `cargo run` and the installed app do not mix), or
  `AFTERSIGHT_SOCKET`. One process for everything: a second launch hands over its path and
  exits. The user's launches take the focus; an agent's only ask for attention when a window
  already shows the repository. Messages are handled in `Shell::logic`, which eframe also calls
  while the window is hidden (`ui` is not). Unix only: elsewhere each launch is its own process.
- **MCP**: JSON-RPC by hand (no async runtime). Calls run on their own threads so waits can be
  cancelled; `wait_for_review` returns "still pending, call again" after 50 s by default,
  because clients drop long calls (Codex: 60 s).
- **`mcp install`** uses each agent's own command when it has one that asks nothing, and edits
  its JSON otherwise (Copilot, Cursor), leaving alone files that are not plain JSON. It registers
  the path of the binary that runs it. `opencode mcp add` writes the v2 format (`mcp.servers`);
  opencode 2.5 still loads v1 entries next to it. Try it with `HOME` on a scratch folder.

### Visual design
- Reference: `design/ui-proposal-v1.png`. Default theme: dark, violet accent `#a78bfa`,
  green/red for added/deleted, amber for modified, blue for untracked. All colors live in
  `theme.rs`. The logo keeps its own violet → blue on every theme.
- **Typography: Inter (UI) + Fira Code (code)**, embedded in the binary so the app looks the
  same on every platform. Chosen by comparing real screenshots of the app with SF Pro/Mono,
  Inter + JetBrains Mono, Geist and IBM Plex. Fira Code shows ligatures (`->` as `→`).
- **Sizes**: 14 px UI / 13.5 px code by default (changeable in the settings). In code, UI sizes
  are written for a 13 px base (`theme::ui_font`, `theme::mono` for monospaced UI text) and diff
  sizes for 12.5 px (`theme::code`); they scale to the chosen sizes. Always use these helpers.
- **Logo: an eye** on the violet → blue gradient tile (proposal A in `design/logo-proposal-v1.png`).
  `logo()` in `ui/mod.rs` paints it flat on the same 100×100 grid as `design/icon.svg`. The
  app icon is the macOS-style version of the same eye: squircle tile (superellipse, generated
  path), drop shadow, light from the top, white eye with a shaded iris. Change the eye in both
  together and re-render with `rsvg-convert -w 1024 -h 1024 design/icon.svg -o assets/icon.png`.
- On macOS the content also covers the (transparent) title bar; the top bar leaves room for
  the traffic lights and is the window's drag area (double click maximizes). The traffic
  lights are centered in the 52 pt top bar with `Frame::set_traffic_lights_position`, called
  every frame (AppKit resets them on each layout); see `TOP_BAR_H` / `TRAFFIC_LIGHTS_LEFT`.
- The invisible native title bar is still there (32 pt on macOS 27, whatever `TOP_BAR_H` is) and
  macOS drags the window from it by itself, so the app sends `StartDrag` only for presses
  below it (`macos::drags_from`): never both. Not solved with `setMovable(false)`, because
  macOS would then leave the window behind when a screen is unplugged.
- Our windows' class is `NSKVONotifying_WinitWindow` at run time, not `WinitWindow`.
- In egui, `ui.vertical` inside a centered horizontal layout still sticks to the top. To
  center a multi-line block (like the repo name over its path), allocate its exact size and
  paint it (`repo_title` in `ui/mod.rs`).
- **Long paths never push controls away.** The file header lays out its right-hand controls
  first and gives the path what is left; `widgets::path_galley` drops leading folders for "…"
  (then cuts the name itself), with the full path on hover. Sidebar folder rows do the same.
  The "changed since review" chip shrinks to an amber dot when it would cut the file name.
- The diff is painted with `ScrollArea::show_rows` and fixed-height rows (`ROW_H`), so only
  what is visible gets drawn and scrolling to a row is arithmetic (`row × theme::row_h()`).
- **Expanding folds** (the unchanged lines between hunks, before the first and after the
  last): the diff thread also reads the file's new side (`git::new_side`: the index for
  Staged, the working tree otherwise; only when the file exists on both sides) and highlights
  all of it into `FileDiff::source`. That is sent as a second event, after the diff, and waits
  for an idle moment, so big files do not delay the diff. `App` keeps how far each fold is
  open per diff (`diff::Fold`, `down` lines from its top, `up` from its bottom) and caches
  the rows built by `diff::layout` (`App::layout`), which every view and the minimap use. Buttons sit in the hunk header's gutter: ↑ shows 20 lines above the hunk,
  ↓ 20 below the previous one, ↕ all when 20 or fewer are left; a fully open fold drops the
  header and the hunks join. `Shift+K` / `Shift+J` do it from the keyboard, in the window and
  the terminal (`App::expand_around`): the hunk is the one under the mouse, or in the middle of
  the view (`row_in_focus`), or the terminal cursor's; joined hunks count as one
  (`diff::fold_near`), and the view scrolls only if needed to show the new lines.
- Side-by-side view: runs of deleted and added lines are paired row by row; the changed word
  is highlighted by stripping the common prefix and suffix of each pair. Both halves share
  one horizontal scroll: the content is widened by what the longest line overflows a half,
  each row is painted over the visible part and only the code is shifted (the gutters stay
  put).

### Images
- When git calls a file binary and its name is of an image, `Images::load` reads both versions
  (`git::sides`: the blobs of the scope, the working tree) and decodes them into
  `LoadedDiff::images`. A version that cannot be decoded says why; if neither can, the file is a
  "Binary file" as before. SVG is text to git: it shows its diff, not the picture.
- Kept at 2048 px per side at most (the texture size every graphics card takes) and 256 MB in the
  diff cache. The first frame of an animation. Files over 64 MB are not decoded.
- Both versions are always drawn at the same scale, so a change of size shows; only tiny ones are
  enlarged. Behind transparent ones, a gray board made from the theme's background and text.
- `App::image_mode` (side by side or slider) takes the place of the diff view in the top bar and
  in `v` while two versions are on screen (`App::comparing_images`); it is not saved.
- Comments go on the file (`c`): there are no lines.
- The terminal draws them side by side in half blocks (`pictures` in `tui/draw.rs`), which works in
  any terminal with 24-bit color, instead of a graphics protocol only some have.

### Terminal version (`aftersight tui`)
- **ratatui + crossterm** (ratatui's `crossterm` feature only). Same binary as the app.
- **It reuses `App`**, not a copy of it: `App::with_waker` takes the function the background
  threads call when they have news (`worker::Waker`), which in the window is egui's
  `request_repaint` and in the terminal a message to the event loop. `App::poll` is the part of
  `tick` every frontend needs. The egui-only parts (`frame`, `handle_keys`, `tick`) are not used.
- In the terminal the scroll fields of `App` count rows and characters, not points.
- Event loop: one thread forwards crossterm events into the same channel as the wake-ups; the
  screen is drawn after each batch of messages, or every 500 ms anyway ("updated N s ago").
- Colors are the app's theme, read from eframe's storage (`app.ron` is a JSON map of strings),
  as 24-bit colors; translucent ones are blended over the theme background, which the whole
  screen is painted with. The diff's colors come from each line's highlighted `LayoutJob`.
- Not a second process of the app: no socket, no updates, no windows. Review marks and
  comments live in `<git dir>/aftersight/`, so the app, the terminal and the agents share them.
- **Comments** go through the same `App` calls as in the window (`comment_file`, `comment_lines`,
  `edit_comment`, `open_draft`, `save_comment`), so hand-over and closing work the same. A
  **line cursor** replaces the window's drag over the numbers: `j`/`k` move it (the view follows
  it, and it stays in sight when the view scrolls), `V` anchors a range and `c` comments on it,
  on the side of its first line (lines of the other side are left out); a mouse drag does the
  same. Without a range, `c` comments on the file. The cursor never sits on the blank rows
  around the diff.
- The comment being written is `App::comment` plus the terminal's own `editor::TextBox` (word
  wrap, cursor, paste); any way of closing it keeps it as a draft, quitting too. It takes every
  key but `Esc` / `Ctrl+S` / `Ctrl+C`, which close it.
- When `App::finished` is set (the user ended the review) the terminal quits, like the window
  closes.
- **Where agents' reviews go** (`review_in.rs`): the window (default) or the terminal. The
  choice is the file `review-in` next to eframe's storage, not a key in `app.ron` (the app
  rewrites that file whole, and the agent's side runs without the app). Set from the settings
  panel or `aftersight review-in`; `request_review` takes `open: "window" | "terminal"` to
  override it in one conversation. In terminal mode nothing is opened (an agent cannot reach
  the user's terminal): the request is written as usual, the agent is told to ask the user to
  run `aftersight tui` (the full path when this binary is not the one on the PATH), and an open
  TUI picks the request up on its next read of the repository.
- **Side by side** uses the same `diff::layout` rows (`Row::Pair`): the cursor's column, then
  two halves around a `│`, each cut and padded to its width by display width (`unicode-width`,
  so wide characters do not push the separator), with one horizontal scroll for both. A row
  has a line on each half: comments go on the right one, or the left one after a click on
  that half (`Tui::left`). `v` keeps the cursor on the same line.
- **Folds**: `e` / `E` on a hunk header (or the bar after the last hunk) call
  `App::expand_fold` like the window's buttons (`Up`, `Down` for the last fold, `All` when 20
  or fewer are left); the cursor and the view stay on the header.
- **File list** as in the window (`build_rows` in `ui/sidebar.rs`): sections, then folders
  (one level, by `FileEntry::dir`), files by name under them; a click on a section or folder
  folds it, with the same keys in `App::collapsed_dirs` (`TODO_KEY`, `DONE_KEY`).
- **Theme** (`t`): a list where moving shows each theme at once (`theme::set_theme`,
  `bump_style`, `App::restyle`), `Enter` keeps it and `Esc` goes back.
- **Sidebar width**: dragging the `│` beside the whole sidebar resizes it (`Tui::resizing`,
  `draw::sidebar_width`), from `SIDEBAR_MIN` (20) to half the screen; until then it is a
  quarter of the screen. The width is the terminal's own (`sidebar_width` in `tui.json`, saved
  when the drag ends): columns are not the window's points. The reduced strip does not resize.
- **Reduced sidebar** (`s`, `App::sidebar_open`): the progress and a mark per file in `n`/`p`
  order (status letter, tick once reviewed, amber dot if changed since); `/` expands it,
  because the filter is in the whole one, like `⌘P` in the window.
- **The terminal's own choice** of theme is saved in `tui.json` next to eframe's
  storage, as it is made; without one, the app's is used (read from `app.ron`). Kept apart
  because a terminal has its own background, and because the app owns `app.ron`.
- **Help** (`?`): the `HELP` table in `draw.rs`. Add a key there when adding one.
- **Filter**: `/` types into `App::filter` (the sidebar's third header row); `↑`/`↓` move
  between the files left, `Enter`/`Esc` stop typing and keep it, `Esc` afterwards clears it.

### Packaging
- **macOS: `scripts/bundle-macos.sh`**, only with tools that ship with macOS (`sips`, `iconutil`,
  `lipo`, `codesign`). Bundle id `dev.aftersight.app`; version from `Cargo.toml`. Signed ad hoc by
  default, which is good for this Mac; `--sign` uses the Developer ID certificate.
- **Versions**: semantic versioning; `Cargo.toml` is the only place with the number. Before
  1.0, features raise the middle number and fixes the last one. Tags are `v0.2.0`.
- **Releases are built by GitHub Actions** (`release.yml`), started from the maintainer's Mac:
  `scripts/release.sh` checks, sets the version, dates the CHANGELOG, runs the tests, asks, and
  pushes the "Release x.y.z" commit with its `vx.y.z` tag. The workflow tests again, builds,
  signs and notarizes (`package-macos.sh`) and makes a **draft** release with the notes
  (`release-notes.sh`); the maintainer publishes it by hand, and until then installed apps do
  not see it (`releases/latest` skips drafts). One human gate, the draft: the signing job runs in
  the `release` environment, which holds the secrets (certificate as a base64 `.p12` and its
  password, App Store Connect API key in base64 with its key and issuer IDs; listed at the top of
  `release.yml`) and lets only `v*` tags use them, without asking for approval (the maintainer
  chose that; it is a GitHub setting, not in the repository). A build that fails
  after the push needs a new version (the commit is on main); a passing re-run of the failed
  jobs is fine for flaky ones. The assets are
  `AfterSight-<version>-macos-arm64.zip` (the app) and `aftersight-cli-<version>-macos-arm64.zip`
  (the same binary by itself, signed with the app's identifier `dev.aftersight.app` and
  notarized, without a ticket inside: a bare binary cannot hold one). Only for Apple Silicon, for
  now (0.2.0 also had Intel, and its asset has no `-arm64`).
- **Linux and Windows**: `aftersight-<version>-linux-x86_64.tar.gz`, `…-linux-arm64.tar.gz`,
  `…-windows-x86_64.zip` and `…-windows-arm64.zip` (binary and license), built and tested by the
  release workflow on native runners (`ubuntu-22.04`, the oldest, for the glibc it needs;
  `ubuntu-22.04-arm`, `windows-latest`, `windows-11-arm`), without the `release` environment:
  nothing to sign. They do not update themselves (`update::Target` is macOS only). Code for one
  system goes behind `cfg`: CI builds every system with warnings as errors. Windows runners check
  out with `core.autocrlf false`, or the scripts and test files would get CRLF.
- **Windows** has no socket (`ipc.rs` is Unix only): each launch is its own process. The binary
  is a console program (commands and the TUI need the terminal); started from Explorer it frees
  the console Windows made just for it (`main.rs`), and an agent starts the app detached from
  its console (`DETACHED_PROCESS`, `cli.rs`).
- **Updates** (`update.rs`): GitHub's latest release is read at start and every 24 h, and never
  installed without a click. Two clicks: one downloads and checks it, the other ("Close and
  install") installs it and restarts. What is updated is what runs (`update::Target`): the
  bundle when the binary is inside one (links are followed), or else the binary by itself. Not a
  `cargo` build (`target/debug`, `target/release`), nor one that `cargo install` or Homebrew
  manage. The window and the terminal (`U` twice, then it `exec`s the new binary with the same
  arguments and `AFTERSIGHT_UPDATED_FROM`) share the code. Made with
  macOS's own `curl`, `ditto` and `codesign` instead of Sparkle or an HTTP crate.
  - The check that matters is the signature (`SIGNED_BY_US`: our bundle id and Developer ID
    team), plus the version it reports. A new certificate from another team would lock
    installed apps out of updates.
  - It looks for the asset `AfterSight-<version>-macos-arm64.zip`, or
    `aftersight-cli-<version>-macos-arm64.zip` for the binary by itself: do not rename them.
  - The new copy is unpacked next to the old one (`.AfterSight-update` or `.aftersight-update`,
    removed when the app closes or starts), checked again and swapped with two renames, undone
    on failure.
    MCP servers already running keep the old binary until their agent restarts.
  - To restart, `Shell` saves the open repositories (`reopen_repos`) and closes; a small shell
    script waits for the process to end and opens the app. It waits for a comment being written.
  - To try it, debug builds read the release from `AFTERSIGHT_RELEASES` (a `file://` JSON like
    GitHub's): put the debug binary in a bundle and offer it one made with
    `bundle-macos.sh --sign` and a higher version.
- Opened from Finder there is no path argument, so the app reopens the last repository or
  asks for a folder.

## Pending / ideas
- Watch the file system (`notify`) instead of polling.
- Stage / unstage from the app.
- Use it on Linux and Windows (only macOS is used daily; the others are built and tested in CI).
- The socket on Windows (one process for everything).
