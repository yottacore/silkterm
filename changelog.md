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

### Changed

- SilkTerm windows that can't be seen, release their GPU memory - even while their shells might be printing.

	- They reclaim GPU memory when needed - almost instantly and undetectably. (This is more of an enhancement to the feature released in the previous version, than a new feature.)

- Config file: Adding or removing a shell, or setting a value back to its default, retains the comments.

- Fixed: A few rare cases where a settings save or backup could overwrite another file or a shell entry.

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
