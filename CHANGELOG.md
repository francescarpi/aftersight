# Changelog

Versions follow [semantic versioning](https://semver.org). Before 1.0, the middle number
goes up with new features and the last one with fixes.

Write each change under *Unreleased*, for the people who use the app; `scripts/release.sh`
turns that section into the next version and its release notes.

## Unreleased

## 0.13.0 - 2027-01-01

- Mark every file as reviewed at once: `Shift+A`, in the window and in the terminal, or the check
  box beside *TO REVIEW*. Only the files in the list: the ones of the tab you are on that match
  the filter.

## 0.12.0 - 2026-12-27

- `Esc` closes AfterSight, in the window and in the terminal. If there are comments, it is the
  same as *Close and notify agent*; if there are none, it just closes. With something open (a
  comment, a list, the settings, the filter), `Esc` still closes that first.

## 0.11.0 - 2026-12-24

- *Close and notify agent*, a button in the agent's bar (`⌘⇧Enter`; `F` or a click in the
  terminal), ends the review whenever you want: the agent gets your comments, even if you have
  not reviewed every file, or your approval if everything is reviewed and there are none.
  AfterSight no longer closes by itself when you review the last file.
- Changed images (PNG, JPEG, GIF, WebP, BMP and ICO) are shown, before and after, with their
  size: side by side or one over the other with a slider (`v`). The terminal draws them side by
  side with colored blocks.

## 0.10.0 - 2026-12-23

- `Space` marks a file as reviewed, instead of `r`, in the window and in `aftersight tui`. In
  the terminal, `Space` no longer goes a page down: use `PageDown` or `Ctrl+F`.
- `Shift+K` and `Shift+J` show 20 more unchanged lines above or below a hunk: in the window,
  the one under the mouse (or in the middle of the view); in the terminal, the cursor's.

## 0.9.1 - 2026-12-21

- Closing AfterSight (the window or the terminal) before reviewing every file gives your
  comments to the agent waiting right away, with the files you did not review, instead of
  leaving it waiting. A question on the whole change no longer needs a full review first.

## 0.9.0 - 2026-12-21

- Astro components (`.astro`) are highlighted: the frontmatter as TypeScript, the template
  as HTML, and the `{expressions}` in it as TSX.

## 0.8.0 - 2026-12-19

- Downloads for Linux and Windows, on x86_64 and ARM: the binary, with the window and the
  terminal versions.

- In `aftersight tui`, drag the line beside the file list to make the list wider or narrower,
  like in the window. The width is kept for next time.

## 0.7.2 - 2026-12-19

- Releases are now built, signed and notarized by GitHub Actions. Nothing changes in the app.

## 0.7.1 - 2026-12-19

- `aftersight version` says which version is installed, like `aftersight --version`.

## 0.7.0 - 2026-12-19

- `aftersight tui` starts with the diff view (unified or side by side) and the reduced sidebar
  last chosen in the window, and the window with the ones last chosen in the terminal.
- `aftersight mcp install` registers a clean path (`…/bin/aftersight`, not `…/bin//aftersight`)
  when the folder is on your `PATH` with a trailing slash, and in that case agents ask you to run
  plain `aftersight tui` instead of the full path.

## 0.6.0 - 2026-12-18

- `aftersight tui` reviews in the terminal: the changed files, their diffs with the app's theme
  and syntax colors, the three scopes, the "reviewed" marks and the comments for a coding agent
  (on lines, on a file or on the whole change), with the agent's bar. Like the window, it closes
  by itself once the agent knows how the review ended. It has the unified and side-by-side views
  (`v`), the unchanged lines between hunks (`e`, `E`), the file filter (`/`), the files in their
  folders as in the window, the reduced sidebar (`s`), its own theme (`t`) and every key in `?`.
- Agents' reviews can go to the terminal instead of the window: choose it in the settings or
  with `aftersight review-in terminal`, or tell the agent. It then asks you to run
  `aftersight tui` instead of opening the window.
- Each release also has the `aftersight` binary by itself, for using only the terminal. It
  updates itself like the app: `aftersight tui` shows when a new version is out, and `U`
  installs it.

## 0.5.0 - 2026-12-17

- `⌘S` (or the button next to the tabs) reduces the sidebar to a narrow strip with the progress of
  the review and a mark per file. It stays that way the next time.
- Comments no longer have to be sent. Leave them while you review: when every file is marked as
  reviewed, the agent gets them all and the window closes, and it opens again with the changes the
  agent made.

## 0.4.0 - 2026-12-17

- Updates are no longer installed as soon as they are downloaded: AfterSight waits until you click
  *Close and install*.

## 0.3.1 - 2026-12-17

- The themes in the settings are in a box that scrolls, so the fonts below are always in view.

## 0.3.0 - 2026-12-17

- Six more themes: Gruvbox Dark and Light, Tokyo Night, One Dark, High Contrast and Amber Phosphor.

## 0.2.2 - 2026-12-17

- macOS: dragging the window by the top part of its bar no longer starts two drags at once,
  which could send it to the wrong screen when there are several.
- macOS: the close, minimize and zoom buttons are centered in the top bar again.

## 0.2.1 - 2026-12-17

- AfterSight updates itself: it looks for a new version when it starts and once a day, and one
  click installs it and opens your repositories again. It can be turned off in the settings,
  and *Check for Updates…* in the AfterSight menu looks right away.
- The app is now only for Macs with Apple Silicon, and the download is smaller.

## 0.2.0 - 2026-12-17

First release with a ready-made app.

- Review the changes of a git repository file by file: unified and side-by-side views, changed
  words highlighted, expandable context, and syntax highlighting for about 200 languages.
- Mark files as reviewed; a file that changes again goes back to pending.
- Coding agents can ask for a review and wait for it, through an MCP server
  (`aftersight mcp install`) or the command line (`aftersight wait`).
- Send comments to the agent: on lines, on a file or on the whole change.
- One window per repository, with the recent ones in the File menu.
- Themes, fonts and sizes to choose from.
