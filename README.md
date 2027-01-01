<p align="center">
  <img src="assets/icon.png" width="96" alt="AfterSight logo">
</p>

<h1 align="center">AfterSight</h1>

<p align="center">A fast app to review the changes in a git repository, file by file — in a window or in the terminal.</p>

<p align="center">
  <a href="https://github.com/francescarpi/aftersight/releases/latest"><img src="https://img.shields.io/github/v/release/francescarpi/aftersight" alt="Latest release"></a>
  <a href="https://github.com/francescarpi/aftersight/releases/latest"><img src="https://img.shields.io/github/downloads/francescarpi/aftersight/latest/total?label=latest%20release%20downloads" alt="Downloads of the latest release"></a>
  <a href="https://github.com/francescarpi/aftersight/releases"><img src="https://img.shields.io/github/downloads/francescarpi/aftersight/total?label=total%20downloads" alt="Total downloads"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/francescarpi/aftersight" alt="MIT license"></a>
</p>

<table>
  <tr>
    <td width="50%"><img src="docs/screenshot.png" alt="The AfterSight window showing the changes of a small Rust project, with two files already reviewed"></td>
    <td width="50%"><img src="docs/screenshot-tui.png" alt="aftersight tui reviewing the same project: an agent waiting, two files reviewed and a comment on two lines"></td>
  </tr>
  <tr>
    <td align="center"><sub>The window</sub></td>
    <td align="center"><sub>The terminal (<code>aftersight tui</code>)</sub></td>
  </tr>
</table>

AfterSight shows which files changed in a repository and the diff of each one, and lets you
mark files as **reviewed** so you always know what is left to read. It is made for going
through what you, or an AI coding agent, just changed before committing.

Written in Rust with [egui](https://github.com/emilk/egui) (window) and
[ratatui](https://ratatui.rs) (terminal). It talks to git through the `git` command line, so
what you see is exactly what `git diff` shows.

## Features

- **Three scopes**: *All* (working tree vs `HEAD`), *Staged* and *Unstaged* (untracked files
  included, shown as fully added).
- **Unified and side-by-side views**, with the changed words highlighted inside each line.
- **Images before and after**, side by side or with a slider (PNG, JPEG, GIF, WebP, BMP, ICO); in
  the terminal, side by side in colored blocks.
- **Expandable context**: show 20 more unchanged lines above or below a hunk, like on GitHub.
- **Syntax highlighting** for about 200 languages (bat's syntax set), detected by extension,
  file name or shebang.
- **Reviewed marks**: reviewed files move to their own section, with a progress bar. If a file
  changes again, its mark is dropped and it is flagged as *changed since review*. Marks are
  stored inside `.git`, so your working tree stays clean.
- **Works with coding agents**: an agent asks for a review, gets your comments, and only
  suggests a commit once everything is reviewed ([see the video](#reviewing-what-a-coding-agent-did)).
- **Window and terminal share everything**: marks, comments, agent reviews, and the
  view and sidebar you last chose.
- **One window per repository**, with *Open Recent*; the last repository opens again on start.
- **Auto-refresh** every 2 seconds in the background, keeping your scroll position.
- **Fast**: git and highlighting run on background threads, and diffs are cached and prefetched.
- **Themes**: AfterSight Dark and Light, Dracula, Nord, Catppuccin, Solarized, Gruvbox, Tokyo
  Night, One Dark, High Contrast and Amber Phosphor.
- **Fonts and sizes**: any installed font for the interface and any monospaced one for code
  (Inter and Fira Code are built in).
- **Updates itself** when a new version is out, only when you ask.

## Install

Download it from the [latest release](https://github.com/francescarpi/aftersight/releases/latest).

macOS (Apple Silicon):

- `AfterSight-<version>-macos-arm64.zip`: the app. Move it to `/Applications`.
- `aftersight-cli-<version>-macos-arm64.zip`: the same binary by itself, if you only want the
  terminal version. Unzip it somewhere on your `PATH`, such as `~/.local/bin`.

Linux (x86_64 or ARM):

- `aftersight-<version>-linux-x86_64.tar.gz` or `aftersight-<version>-linux-arm64.tar.gz`: the
  binary, window and terminal versions in one. Unpack it somewhere on your `PATH`, such as
  `~/.local/bin`. It does not update itself: download the new version.

Windows (x86_64 or ARM):

- `aftersight-<version>-windows-x86_64.zip` or `aftersight-<version>-windows-arm64.zip`:
  `aftersight.exe`, window and terminal versions in one. Unzip it into a folder on your `PATH`.
  It does not update itself, and each launch opens its own window instead of reusing the app
  already open.

All of them need `git` on the `PATH`. Mostly used on macOS so far; Linux and Windows are built
and tested automatically, but little used.

### From source

With a recent stable Rust toolchain (edition 2024):

```sh
cargo build --release              # the binary: target/release/aftersight
scripts/bundle-macos.sh            # the macOS app: target/bundle/AfterSight.app
scripts/bundle-macos.sh --install  # ...and copy it to /Applications
```

A bundle built this way is signed ad hoc, which is fine for your own Mac.

## Usage

```sh
aftersight /path/to/repo   # open a repository in a window (any subfolder works)
aftersight                 # no path: reopen the last repository, or ask for one
aftersight tui [PATH]      # review in the terminal (default: the current folder)
aftersight --help          # every command
```

Opened from Finder, the app reopens the last repository (or asks for a folder). The terminal
version needs a terminal with 24-bit color; it uses the app's theme until you pick its own.

### Keyboard shortcuts

On Windows and Linux, `⌘` is `Ctrl`.

| Action | Window | Terminal |
|---|---|---|
| Next / previous file | `n` / `p`, `Ctrl+N` / `Ctrl+P` | `n` / `p` |
| Scroll down / up (terminal: move the line cursor) | `j` / `k`, `↓` / `↑` | `j` / `k`, `↓` / `↑` |
| First / last line | — | `g` / `G` |
| Page down / up | — | `PageDown` / `PageUp`, `Ctrl+F` / `Ctrl+B` |
| Half a page down / up | — | `Ctrl+D` / `Ctrl+U` |
| Scroll sideways | `h` / `l`, `←` / `→` | `h` / `l`, `←` / `→` |
| Scope: All, Staged, Unstaged | sidebar tabs | `1` / `2` / `3`, `Tab` |
| Toggle unified / side-by-side view | `v` | `v` |
| Images: side by side or slider | `v` | — |
| Show more unchanged lines above / below the hunk | `Shift+K` / `Shift+J` (the hunk under the mouse, or in the middle) | `Shift+K` / `Shift+J` (the cursor's hunk) |
| Show more unchanged lines / all of them | arrows on the hunk header | `e` / `E` on a hunk header |
| Filter files | `⌘P` (`Esc` leaves it) | `/` (`Enter` done, `Esc` clears it) |
| Mark as reviewed and go to the next file | `Space` | `Space` |
| Mark every file in the list as reviewed | `Shift+A`, or the check box of *TO REVIEW* | `Shift+A` |
| Pick lines to comment on | `+` in the gutter, or drag over the numbers | `V`, or drag with the mouse |
| Comment on the picked lines, or on the file | `c` | `c` |
| Comment on the whole change | `Shift+C` | `Shift+C` |
| List the comments | the agent bar | `L` |
| Close a comment (it is kept as a draft) | `⌘Enter`, `Esc` | `Esc`, `Ctrl+S` |
| Close and notify the agent | `⌘⇧Enter`, or the button in the agent bar | `F`, or a click on it |
| Reduce or expand the sidebar | `⌘S` | `s` |
| Theme | `⌘,` (settings) | `t` |
| Refresh | `⌘R` | `Ctrl+R` |
| Open a repository | `⌘O` | — |
| Close; with comments, notify the agent too | `Esc` | `Esc` |
| Close the window / quit | `⌘W` | `q`, `Ctrl+C` |
| Settings | `⌘,` | — |
| Update, when a new version is out | the update notice | `U`, then `U` again |
| Every key | — | `?` |

In the terminal, the mouse also scrolls the diff and picks files; side by side, a drag picks
lines on the half you click. A click on a section or folder folds it in both versions, and
dragging the line beside the file list resizes it in both.

## Reviewing what a coding agent did

<p align="center"><img src="docs/explainer.gif" alt="How AfterSight reviews a coding agent's changes" width="960"></p>

<p align="center"><sub>How it works, in 77 seconds</sub></p>

Add AfterSight's MCP server to the agents you have installed (Claude Code, opencode, Codex
CLI, Gemini CLI, GitHub Copilot CLI, Cursor). It asks which ones:

```sh
/Applications/AfterSight.app/Contents/MacOS/aftersight mcp install
```

Or name them: `aftersight mcp install claude opencode` (`all` for every one found). Run it
from the binary you will keep using, since the agents are given its path, and restart them.

From then on, when an agent finishes its changes:

1. It opens the repository in AfterSight and waits. A bar says so, with a summary of what it did.
2. You review. Mark each file as reviewed and, to request changes, comment on lines, on a file
   or on the whole change. Until you end the review you can still edit or delete comments.
3. Press *Close and notify agent* when you are done, whether or not you reviewed every file: the
   agent gets all your comments, with the code they are on. It makes the changes and asks again: the files you
   commented on and the ones it touched are back in *to review*.
4. When you press it with everything reviewed and no comments, the agent suggests committing.

`Esc` closes AfterSight too: with comments it is the same as that button, and without them it just
closes. Closing the window (or quitting the terminal) any other way with an agent waiting also
gives it your comments.

Agents cannot mark files as reviewed: only you can. To make sure an agent always asks, add
something like this to your `AGENTS.md` or `CLAUDE.md`:

> After changing files, call AfterSight's `request_review` and then `wait_for_review` until
> the user ends the review. Do not suggest a commit before that.

### In the terminal

To review in the terminal instead of a window, choose it under *Agents' reviews open in* in
the settings, or run `aftersight review-in terminal` (`window` to go back). The agent then asks
you to run `aftersight tui`; if it is already open on the repository, the request shows up
there by itself. You can also tell an agent "I review in the terminal" for one conversation.

### Without MCP

Agents without MCP, and scripts, can use the command line:

```sh
aftersight wait -m "What I changed"   # opens the repository, waits, prints the result
aftersight status                     # how the review is going, without waiting
```

Both exit with 0 when everything is reviewed, 2 if you left comments and 3 if files are still
to review, so `aftersight status` also works as a check before a commit.

## Updates

AfterSight looks for a new version on GitHub when it starts and once a day (you can turn that
off in the settings). Nothing is installed without you: the first click downloads it and
checks that it is signed by AfterSight's developer, the second installs it and restarts with
the same repositories open. Afterwards, restart your coding agents so they use the new version.

Builds made with `cargo` are not updated this way.

## Development

```sh
cargo build
cargo test                                          # unit, git and headless UI tests
cargo test -q time_load -- --ignored --nocapture    # times git / parsing / highlighting
```

To publish a version (maintainer only), write what changed under *Unreleased* in
[`CHANGELOG.md`](CHANGELOG.md) and run:

```sh
scripts/release.sh 0.8.0 --dry-run   # shows the notes, changes nothing
scripts/release.sh 0.8.0             # tests, asks, then pushes the version commit and its tag
```

GitHub Actions then tests, signs and notarizes the app, builds the Linux and Windows downloads
and leaves a draft release to publish.

See [`AGENTS.md`](AGENTS.md) for the code layout and the design decisions behind it.

## Roadmap

- Watch the file system instead of polling.
- Stage / unstage from the app.
- Use it more on Linux and Windows.

## License

[MIT](LICENSE). The built-in fonts, [Inter](https://rsms.me/inter/) and
[Fira Code](https://github.com/tonsky/FiraCode), keep their own SIL Open Font License (see
`assets/fonts/`).
