<!-- markdownlint-disable MD007 -- Unordered list indentation -->
<!-- markdownlint-disable MD010 -- No hard tabs -->
<!-- markdownlint-disable MD033 -- No inline html -->
<!-- markdownlint-disable MD055 -- Table pipe style [Expected: leading_and_trailing; Actual: leading_only; Missing trailing pipe] -->
<!-- markdownlint-disable MD041 -- First line in a file should be a top-level heading -->

# Changelog

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

<!--
## vNEXT - DATE

### Notes

### Added

### Changed

### Removed

### Other work
-->

## v1.0.0-rc.1 - 2026-12-10

### Notes

- This is the first release candidate for 1.0.

### Added

- Find: Ctrl+Shift+F, or Command+F on macOS, searches the focused pane and its scrollback. It's on the Edit and right-click menus too.

	- Find next and Find previous, on the Edit menu, repeat the last search with the dialog closed. They can be given hotkeys on the Keys tab. On macOS they're Command+G and Shift+Command+G.

- The git-aware prompts have a powerline style, with colored blocks joined by arrows. It's the default, and "Git-aware prompt style" on the Shell tab of Settings, or `shell.prompt_style`, switches back to plain.

- The git-aware prompts show the day of the week before the time.

- The powerline separators are drawn by SilkTerm, so they work with any font, in other prompts too.

### Changed

- SilkTerm windows that can't be seen, release their GPU memory - even while their shells might be printing.

	- They reclaim GPU memory when needed - almost instantly and undetectably. (This is more of an enhancement to the feature released in the previous version, than a new feature.)

- Config file: Adding or removing a shell, or setting a value back to its default, retains the comments.

- Fixed: A few rare cases where a settings save or backup could overwrite another file or a shell entry.

- Fixed: Solid progress bars and other block characters had faint lines between the blocks.

- Fixed: The arrows in a powerline prompt could be a different color from the block beside them.

- Fixed: On macOS, a touchpad scrolled much too far in programs that use the mouse, such as `vim` and `tmux`, and a slow swipe went too far everywhere.

- Fixed: A slow touchpad swipe or a hi-res wheel now scrolls `less` and `man`, and a sideways swipe no longer scrolls down.

- Fixed: On macOS, Shift and a plain mouse's wheel didn't scroll the scrollback.

- Fixed: On macOS with XQuartz installed, every launch took the remote profile, with no wallpaper.

- Fixed: A shell installed under a folder with an apostrophe in its name, such as `C:\Users\O'Brien`, was missing from the shell list.

- Fixed: Dropping a Shift+dragged pane after its shell ended, or after changing tabs, left a pane that no longer resized.

- Fixed: A menu left open stayed up after switching to another window, and typing on return picked rows in it.

- Fixed: On X11, a volume key or another program's hotkey moved the highlight in an open menu, or in a list in Settings, from the row the arrow keys picked to the one under the pointer.

- Fixed: With a non-Latin keyboard layout, such as Russian, Greek, Hebrew, or Arabic, Ctrl+C and the other Ctrl and Alt shortcuts did nothing.

- Fixed: Several lines pasted into a program that had just started could run one by one, instead of going in as one paste.

- Fixed: In Settings, a paste lost its line breaks, and one too long for its box was cut short. Line breaks are spaces now, and a paste that doesn't fit is refused with a message.

- Fixed: With the git-aware prompt, changing to the folder of a downloaded repository could run a command named in that repository's own config, such as `core.fsmonitor`, a filter, or a partial clone's remote.

- Fixed: In a git repository, the git-aware prompt in PowerShell changed `$LASTEXITCODE`, and could add its own errors to `$Error`.

- Fixed: Scrolling back with the mouse wheel in a full-screen program could smear a message that shows up at the bottom, such as "Jump to bottom", until the scroll settled.

- Fixed: While text was sliding, Chinese characters and emoji could go missing from their row, or be drawn over the rows that stay still, such as an input line.

- Fixed: The background, the selection, and the block cursor covered only the left half of a Chinese character or an emoji.

- Fixed: Double-clicking a path, file name, or web address at the end of a sentence could take the period too.

- Fixed: Double-clicking a path with another path after it, such as in `cp /etc/hosts /tmp/x`, selected both.

- Fixed: Double-clicking a path in backticks took the closing backtick, and a quoted path was cut at a space in its last part.

- Fixed: Double-clicking a path cut the file name off after a version number, as in `/srv/pkg_1.2.3_amd64.deb`.

- Settings marks remembering the window size per monitor as experimental.

- The one-line Linux installer no longer exits without installing when run without an interactive terminal.

- On Windows, file associations recover from an interrupted registry write.

- Messages at launch about the settings file now also displays the line number.

- Release notes list the downloads first, by OS and CPU.

## v1.0.0-beta4 - 2026-11-26

### Notes

- The project moved to [yottacore/silkterm](https://github.com/yottacore/silkterm). Old links still redirect.

- The settings file is SHCL format 3 now. A file from an earlier beta is converted on the first launch, and the old one is kept as a backup just in case.

- This is the first release to be documented here.

### Added

- New minimap feature. The scrollback history appears on the right side of the terminal. (Turned on by default.) It can't work in some TUIs (e.g. `nano`), in which case it's not shown.

- Tabs name themselves from the shell, program, or folder. Can also be renamed by the program (a pretty standard feature), or can be manually overridden by the user, by double-clicking on the title.

- New tabs, splits, and windows start in the folder of the pane you're in.

- SilkTerm finds the shells on the system, WSL distributions included. Each new tab can also start in its own tmux session.

- bash and PowerShell can optionally have a nice git-aware prompt.

- On Windows, scripts and folders can be opened in SilkTerm from Explorer.

- Window size and zoom are remembered per monitor.

	- This will probably perpetually be an "experimental" feature off by default. Even though I have several hardware and VM testing rigs, I can't test on all possible combinations, and it's a tricky problem to solve with unpredictable wake-up times per-monitor. Never crashes or loses data, there just can't be a guarantee it will restore to the exact expected position every time for every multimonitor combination, when they wake up from power saving mode.

- Text colors optionally auto-select to compliment (and stand out on) wallpaper color.

- A performance profile is automagically picked on the first run, and a basic temporary profile is chosen when used over common remote desktops. (All can be manually overridden.)

- An idle window releases its memory and GPU resources, and recovers nearly instantly once needed.

	- This is important for running numerous terminals, all which run in their own process for stability. (A future version will allow running all in a single process but unless you have an old/slow rig, I'd advise multi-process mode.)

- Double-click intelligently selects whole paths, URLs, etc.

- Settings has a search box, and most relevant settings activate immediately in every other open window.

- There's a new fourth theme, and light or dark can be set to follow the system.

- A program in a pane can set the clipboard.

- A contrast floor and a text outline can be used along with the scrim.

- A wallpaper can set its own visibility and blur, and `--wallpaper` changes it from inside a pane.

- There are new docs for usage and installing, and a glossary.

### Changed

- Smooth output scrolling works in full-screen programs like `less` and `vim` too. (This is game-changing.)

- There are lots of fixes and speedups, mostly around saving settings, Wayland, and Windows.

### Removed

- The wallpaper pack is a separate download now, and a single default "rainbow paper" wallpaper is built in to the executable.

### Other work

- There are many more tests, and a lots of build and release cleanup.
