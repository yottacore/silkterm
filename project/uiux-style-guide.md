<!-- markdownlint-disable MD007 -- Unordered list indentation -->
<!-- markdownlint-disable MD010 -- No hard tabs -->
<!-- markdownlint-disable MD041 -- First line in a file should be a top-level heading -->

<!-- TOC ignore:true -->
# UI/UX style guide

How SilkTerm's own interface is meant to look and behave. It's about the menu bar, the right-click menu, the Settings dialog, the About box, and the chrome around the panes. It says nothing about the terminal grid itself, which is the program's output rather than its interface.

These rules follow what's already built, tidied where they contradicted each other. Where the code and this file disagree, the file is the intent. See [Known deviations](#known-deviations) for the ones that are known and still open.

For prose, comments, naming, and Rust conventions, see [`style-guide.md`](../style-guide.md). That guide is for what gets written about the program, and this one is for what the program shows.

<!-- TOC ignore:true -->
## Table of contents

<!-- TOC -->

- [Principles](#principles)
- [Words](#words)
- [Menus](#menus)
- [Settings dialog](#settings-dialog)
	- [Tabs](#tabs)
	- [Search](#search)
	- [Groups and sub-groups](#groups-and-sub-groups)
	- [Rows](#rows)
	- [The color picker](#the-color-picker)
- [Buttons and prompts](#buttons-and-prompts)
- [Flyover help](#flyover-help)
- [Layout and measurement](#layout-and-measurement)
- [Color roles](#color-roles)
- [Keyboard](#keyboard)
- [Known deviations](#known-deviations)
- [Copyright and license](#copyright-and-license)

<!-- /TOC -->

## Principles

- A terminal is a tool someone stares at all day. Chrome should be quiet and still, and stay out of the way of the text.

- Nothing in the interface may block the first frame. Anything slow runs on a worker thread and appears when it is ready.

- Prefer deriving a piece of state over storing it. If the file on disk or the thing on screen already implies the answer, compute it.

- A control explains itself by its label wherever it can. Flyover help is for the ones that can't.

- Never surprise. A control that looks standard behaves the standard way, and a familiar keystroke does the familiar thing or is passed to the shell untouched.

## Words

- Sentence case everywhere. That goes for menu titles, menu items, tab names, headings, labels, and buttons. Only proper nouns and product names keep their capitals ("PowerShell 7", "Nushell", "SilkTerm").

- No trailing colon on a label that stands in its own column, because the layout already separates it from its control. A colon is right where a label and its value share one line, such as the About box's `Renderer: ...`, the tab flyover's table, and the menu bar's `Copy on:` lead-in.

- No terminating punctuation on a label or a button caption. The About box's `Support SilkTerm!` is the one exception, and it's deliberate. An ask for money reads badly flattened into a filing label.

- An item that opens a further dialog ends in a single ellipsis character, with no space before it: `Settings…`, `About…`, `Save as…`. An item that only asks for confirmation doesn't.

- Units go on the end of the label, separated by a space, with no brackets: `Opacity %`, `Blur px`, `Rate s`. The value beside the control shows the number alone.

- Keyboard shortcuts shown in a menu go in parentheses at the end of the item, written with `+` between every part and no spaces: `Copy (Ctrl+Shift+C)`, `Fullscreen (F11)`.
	- On macOS a row with a Command chord shows that chord instead, with the modifiers in Apple's order: `Copy (Command+C)`, `Fullscreen (Control+Command+F)`. The system menu bar draws the chord itself, so its labels don't have one.

- Say what a thing is rather than what the code calls it. "File or folder", not "Path". "Visibility", not "Alpha". "Handle" and "Track", not "Thumb" and "Trough".

- Avoid jargon that only a developer would recognize. There are 2 exceptions:
	- A term specific to SilkTerm that has no plainer name. Define it in [`glossary.md`](../glossary.md).
	- An option that picks a named technique, where the name is the only accurate label for it. The scrim's `Distance field` and `Half-normal` are of this kind. These go in the glossary too.

## Menus

- The menu bar's dropdowns and the right-click menu over a pane draw from the same entry list and the same renderer.

- The menu bar is File, Edit, View, Tabs, Panes, and Help. A new action goes in the menu whose noun it acts on.

- On macOS the same menus go in the system menu bar, after an app menu with About, Settings…, Hide, and Quit. There isn't any in-window bar there, so View doesn't have a Menu bar row and `--hide-menu` does nothing. File gains New window. Help is left off, since About was its only row. Each row with an Apple standard shortcut takes its Command chord.

- The right side of the menu bar has the focused pane's 2 auto-copy checkboxes, so their state is visible without opening anything. It's the only thing on the bar that isn't a menu. When the window narrows it sheds its lead-in, then its words, then itself, rather than overlapping the titles.

- On macOS the 2 auto-copy switches are the Copy on select and Copy on output rows in Edit, checked to follow the focused pane. The system menu bar doesn't have a place for a control that isn't a menu.

- Find next and Find previous are on Edit only. The right-click menu has `Find…` alone, since its dialog has both as buttons.

- The right-click menu is the pane's own menu. It's a selection from the bar rather than a copy of it. It has the actions worth having without a trip to the bar, plus items that only make sense at the pointer, such as the 2 link actions that appear only when the click was on a link. It also has 2 window-chrome rows, Menu bar and Bare window under it, because with the bar hidden nothing else can bring it back or leave a bare window.

- On macOS the right-click menu doesn't have a Menu bar row, since there isn't an in-window bar to bring back.

- Order within a menu: the most-used action first, related actions adjacent, destructive actions last in their group.

- A separator is for grouping rather than decoration. Every separator must have a reason a reader could name.

- A toggle names the thing itself and draws a check mark while that thing is on. `Window frame`, not `Hide window frame`. Checked always means present or active, so a column of checkmarks reads one way down. A caption never changes to describe the other state.

- A submenu is for one homogeneous list that would otherwise swamp its parent. The installed shells are the only case today. It opens beside its parent row, never over it.

- Accelerator letters are unique within one menu, and the first match wins, so a letter spent early is spent. A row that can't get a distinct letter goes without one rather than stealing one.
	- A letter picks its row on its own, with Shift, or with Alt alone. With Ctrl or Command held it's a chord, and does nothing while a menu is open, so Ctrl+Shift+C over the Tabs menu can't close the tab.

- Nothing in a menu is disabled and left visible unless its absence would be more confusing than its being gray.
	- "New tab in tmux" is left out where tmux can't be found, which is always on Windows.

## Settings dialog

The dialog is declared in `settings_ui.shcl`, which is the file to edit when adding or moving a row.

### Tabs

- Tabs run down the left side, on the gutter strip, each as wide as the list, with a line along its right dividing it from the rows. SilkTerm's are Silk, Appearance, Movement, Window, Program, Shell, and Keys, with Themes, Background, Text, and Cursor under Appearance. The dialog code can put them left to right along the top instead, standing on the line that divides the strip from the rows below.

- A tab may contain tabs. Down the side they are always listed, stepped in under it. Across the top its sub-tabs show in a row under the strip only while it is current. The current tab and the tab it's under both read as current. A click on the parent opens its first sub-tab, and does nothing while one of them is already open. Any depth works, though more than 2 levels is poor design.

- Tabs don't take keyboard focus. They're clicked, or changed with the tab chords, and otherwise show where the user is.

- A tab is about one subject. The ceiling is about 7, and past that the subject is probably 2 subjects.

### Search

- A search box is between the tabs and the rows, and stays put when the rows scroll. Empty, it shows `Search (Ctrl+F)`.

- With text in it, a list of matches takes the place of the rows. Label matches come first, then matches on a row's aliases, then loose ones such as a typo. An empty list says so in one line.

- A match reads as a path, with ⏵ between the parts: `Appearance ⏵ Text ⏵ Font ⏵ Family`. The heading is left out where it only repeats the tab's title. An alias that found the row follows in parentheses. The matched text is bold, a step larger, and in the highlight color.

- Picking one goes to its row, scrolls it into view, marks it for a moment in the highlight color, and puts the keyboard focus on it. The box empties.

- Aliases are for words people search by that the label doesn't have, such as "typeface" for Family. An alias that's already in the label is noise.

- A tab's first heading may repeat the tab's own name, in which case it draws nothing. It stays in the declarations because a heading is also what assigns the rows under it to a tab.

### Groups and sub-groups

- A group is a titled section within a tab, separated by a rule and by clear space above it. The heading belongs to what follows it, so the space above a heading is larger than the space below it.

- A sub-group isn't declared. It is a row followed by rows at a greater indent. The leader is a real control rather than a title.

- Only labels indent. Every control stays in its column, whatever the depth.
	- A shared line of toggles is the one exception, under Rows.

- A sub-group's leader is usually the switch that sets whether its members do anything. Members stay live and indented when it is off, so they can be set up first, and changing one turns the switch on. A switch whose members get values of the program's own while it is on works the other way round, below.

### Rows

- Each row edits one setting, and its label names that setting in plain words.

- A pair of rows may share a line where neither earns one of its own and the 2 belong together. The upper one keeps the label column, and its label has to name both halves. The lower one is declared `beside`, takes the right half of the control column, and has its own label only if its control doesn't say what it is. A single revert control at the end of the line works for both.
	- A run of toggles may share one line the same way. That line leaves the label and control columns. It starts where the first label would, each label is right before its own box, the first one's too, and a wider gap comes before the next label. Both gaps grow with the interface font, so a large one keeps each label clear of its box. Where the line shares its group with other rows, as the Silk tab's hardware check line does, its first box stays in the control column under theirs and only the toggles after it pack. Each toggle has its own flyover, and the first one's label names only itself, since the rest name themselves. The one revert control at the end of the line puts back all of them.

- Row kinds are: heading, toggle, slider, color, text, radio, dropdown, pair, hotkey, buttons, and shells. The last 2 are one-offs. A `buttons` row doesn't have a value and acts on the row above it. `shells` is the Shell tab's grid, one declared row that draws a line per stored shell. A new kind needs a reason that no existing kind handles.
	- A row or a whole group that only applies to one platform is declared with `windows: true` and left out of every other build. Rows aren't grayed for that, since a control that can never work there is noise.
	- A row that can't work on the desktop it is running on is grayed instead, with a flyover saying why. The tmux rows are grayed where tmux can't run.

- A slider has a number field beside it, and the field is the way to enter an exact value.
	- A slider whose range spans orders of magnitude, such as the 2 idle waits, has a log track, so each doubling gets the same travel.
	- A row without a % or a limit of its own takes a typed number past the slider's end, up to a cap set per row. The handle stays at the end and the field shows the number. Below the slider's start still clamps.
	- Every slider's field is one width, wide enough for the longest number any slider can show in the interface font, so the sliders all end in one column. At an ordinary font that is the floor, and nothing moves.

- A color row has a chip and a hex field, and they are 2 separate stops. The chip opens the picker, and the hex field takes a value that is already known.

- A fraction stored as 0..1 is shown as a whole percent. The file stores the decimal.

- Every row with a value has a revert control at the right edge, which puts the default back. A heading, a `buttons` row, and the shells grid don't have a single value, so they don't have a revert control.
	- The Windows file-type rows are the exception. Each is a `buttons` row whose Register writes the registry at once, and its revert control puts back what Register replaced. The arrow is lit while the registry names SilkTerm, and its flyover says what it puts back.

- Every row must write what it edits. A row whose setting is never persisted is worse than no row, because the change appears to take and then vanishes at the next launch.

- Why a row is grayed out beats what it does, so a row grayed by the machine says so in its flyover in place of its usual text. A row grayed by another setting doesn't say anything extra, because the switch that did it is the row above. A row set by a preset isn't grayed at all. It takes input, and its flyover says it is showing the preset's value.

- A setting the program can work out for itself has a switch above it, as [Settings with an automatic value](design_docs/20261008-180516_automatic_settings.md) describes. "Use system font" over Family and Size is one.
	- It is never grayed for being automatic, and doesn't have a mark or style of its own. While the switch is on, its box shows the value in use.
	- A value typed, dragged, or stepped to turns the switch off. The other rows under it keep what they show.
	- Turning the switch on sets the values typed under it aside, and turning it off brings them back.
	- A few settings have a rule and no switch. They're Open command, whose rule is the desktop's opener, and File or folder, with the usual folder or the built-in picture. With no value set, the rule's answer is the default, and the revert control puts it back.
	- File or folder edits whichever of the 2 its box shows. Its revert control puts back both.

- The performance profile and the theme are dropdowns of presets, with Custom beside them. A row a preset sets shows the preset's value. Changing it puts a `*` after the preset's name, and Custom stays as it was. Picking another entry drops the `*` changes.
	- A saved theme stores a font as well. A pick sets it only while "Font settings ignore themes", under Mode on the Themes tab, is off, and then a font that differs from the theme's also puts a `*` after its name.

- A row that may not work on every desktop has a warning mark after its label, which is a small triangle in the label's color, never red. What the row depends on goes at the end of the row's flyover, which shows over the mark like the rest of the row.
	- A row that keeps a window from giving its graphics memory back gets one too, as Transparency does on Windows. So does "Free resources when idle", since some graphics drivers have trouble with it.
	- A mark says only what applies where it is shown. Transparency's memory note is in the Windows build alone, since only there does a visible window with Transparency on never give its memory back.

### The color picker

- A chip opens a box over the panel, modal the way a prompt is. It has a saturation and brightness square, a hue strip down its right side, 6 value boxes, and Cancel and OK at the bottom right with OK the default.

- The box is titled with the row's own label, so it is plain which color is being chosen.

- The value boxes are Red %, Green %, Blue %, Brightness %, Saturation %, and Hex, top to bottom. There isn't a hue box, since the strip is the hue control.

- Changes show on the row behind the box as they are made. Cancel puts back what the row had when the box opened.

- The marker on the square is a ring in whichever of black or white can be seen on the color under it. The strip's marker is black and white together, since every point on it is a full-strength color.

- Arrows adjust whatever has focus, by the same step a number box takes. The square and the strip are also draggable, which is faster, but it isn't the only way.

## Buttons and prompts

- Footer buttons are at the bottom right, in the order Cancel, Apply, OK, left to right. OK is the default and is marked as such.

- The footer stands well clear of the rows above it, about twice the gap between 2 ordinary rows. It is the one place a stray click is expensive, so it must not read as another row.

- Cancel discards every change. Apply commits without closing. OK commits and closes.

- A button caption is a verb or a standard word, never a sentence.

- A prompt asking for text is a small box with one line of instruction, an entry field with its existing value selected, and Cancel and OK at the bottom right.

- The instruction is an imperative naming what to type, with no terminating period: `Enter a name for the new theme`. Prompts doing the same job word it the same way.

- A confirmation names what is about to happen and quotes the thing by name: `Really delete theme "Matrix"?`

- OK is the default in every prompt, including a confirmation to delete. Nothing SilkTerm deletes is unrecoverable enough to justify making the reader reach for the other button every time.

- Find's buttons go Close, Previous, Next, as they do in xfce4-terminal. Previous is the default and is outlined, though it isn't last. Both are gray while there's nothing to look for.

- A dialog blocks the terminal while it's open. Find is the exception, since it's used along with the text it searches.

- A question with more than one answer names each answer on its own button, with Cancel first and the default last, at the bottom right. Closing a pane SilkTerm started in tmux asks Cancel, End, or Detach, and Detach is the default, since it loses nothing. A "Don't ask me next time" box above the buttons stores the answer given in the setting the question stands for.

- A red mark is only for removal. Nothing else in the interface is red.

## Flyover help

There are 4 kinds: a Settings row, a menu item, a link or button in the About box, and a tab in the strip. They share the rest delay, the wrapping, and the placement rules, and nothing else. Each is drawn by its own caller, in its own font.

- There's one rest delay for every tip in the program. A menu that showed its tip faster than the tab strip would read as a different kind of thing.

- A row's tip shows wherever the pointer rests on that row: its label, a warning mark, each option's label, and every part of its control. The revert control is the one part with a tip of its own. A pair, such as Visibility's Scrim and Outline on the Cursor tab, is 2 settings, so each half has its own. A packed line of toggles is separate settings too, and each has its own tip.

- A row whose value is automatic or comes from a preset ends its tip, after a blank line, with one line on where the value comes from: `Automatic.`, `Automatic. Your value, 14, is kept for later.`, `From the High profile.`, or `Changed. The High profile's value is 50.` A dropdown with a `*` names the rows changed under it.

- Any other row with a value ends its tip with `Current value: ...` and `Default value: ...` on 2 lines, after a blank line where text comes before them, but only while the 2 differ. They are written the way the row writes them: the number in its box, On or Off, the option's own words, a color's hex. A row with a line on where its value comes from gets neither.

- Only controls whose label doesn't already say what they do get a tip. The test is the tip itself. If it restates the label in other words, delete it and fix the label. A dialog of rendering settings will need one on most of its rows, because a name can't say what a falloff curve or an easing time does to the picture.

- A tip that explains a control is prose, with 1 to 3 complete sentences, each ending in a period. Usually 2 is enough, and a third has to answer the obvious follow-on question rather than pad.

- The tab strip's tip is the exception, and it isn't prose at all. It reports facts about a tab as an aligned `Key: value` table, in the terminal font, because spaces don't align anything in a proportional one. A value too wide for the window goes on over more lines, starting in the value column, so the keys still read down the left.

- A tip's box stands off whatever it hangs from. In the main window that is a warmed lift off the menu color, since the default menu background is the inactive tab's own. In the dialogs it's the button shade against the panel. None of it can be edited separately, since the tip follows the menu or the panel color it is derived from.

- Text wraps to the panel, so a longer sentence or a larger interface font can't push it off an edge.

- Placement depends on what is being described. A tip for a row goes under the control and flips above it near the bottom edge. A tip for a menu row goes beside the popup, because a box under the row would cover the rows being chosen between.

- A tip never has an action, a link, or anything the pointer has to reach.

- A tip is drawn on top of everything else in its window, an open list or menu included. While a dropdown or a field menu is open, nothing behind it shows a tip.

- A window without the focus doesn't show any tips, and a tip already up goes away. When the focus comes back, tips wait for the pointer to move.

## Layout and measurement

- Every measurement is in DIP, a CSS pixel at 1/96 inch, multiplied by the display's scale factor on its way to the screen. Nothing is scaled twice.

- Where that conversion happens differs by surface, and both are right for what they are.
	- The Settings dialog solves its whole layout in DIP and converts once at the boundary. It has a real layout pass, and a stray conversion inside it would be scaled again on the way out.
	- The main window's chrome and the About box convert each constant where it is used. Neither has a layout pass to convert at the end of, and inventing a second coordinate space for a handful of numbers would cost more than it saved.

- Measurements are floors rather than fixed sizes. Content that needs more room gets it. A wide label pushes the panel wider, and a taller interface font makes rows taller. A number set too small loses to the content. One set too large gives a roomier dialog. Neither can break the layout.

- Chrome sizes off the interface font rather than a constant. Changing the desktop font size must move everything together.
	- A column that contains text is measured in the interface font, with its declared width as the floor. That goes for the revert control, the Shell tab's date and Active columns, and the color picker's labels and value boxes. Where the text can't be known ahead, as with a shell's name, the column grows in step with the UI line height above the 11 pt default's, the same as the gap beside a label.

- Text is centered on its visible ink box rather than its line box. Curated single-line labels center on ascender-to-baseline. Anything that may have descenders, such as a path, centers on ascent plus descent.

- A focused boxed control draws exactly one outline.

- A pixel-valued setting steps in whole pixels. Only line height has decimals.

- The dialog opens at the size its tallest tab wants, or at what the screen leaves, whichever is smaller. The Shell tab is left out of that, since its list grows with each shell and scrolls instead. The Keys tab is left out too, since its list of hotkeys is long and scrolls. The screen's share is the work area, which is what a window can occupy once the taskbar and any docks have taken theirs, less the frame the window manager puts around it. A monitor's full height isn't that, and using it is how the footer buttons end up behind a taskbar.

- It can be resized. A resize that passes within a few pixels of the default size settles on it, and the size it is left at is used again for the rest of the session. Nothing about it is written to the config, so a new run opens at the default size again.

- If it's too short the rows scroll, and if it's too narrow they scroll sideways. The tab strip and the footer buttons stay out of the vertical scroll, so there is always a way out of the dialog and always a way to another tab.
	- The rows that scroll are a shade toward `gutter`, so the search box's band and the footer read lighter than them. Each band has a 1 DIP line along the rows, so they don't read as rows. They look the same on every tab, whether it scrolls or not, since a look that came and went from tab to tab would only be noise.

- Controls in the middle of a row are variable width and take whatever the window's width leaves them. What's fixed is what lines up. Labels and the left edge of every control align on the left, and the revert control, a slider's number field, and a text control's own right edge align on the right.

## Color roles

There are 12 editable colors, and each has one job. All 12 are on the Themes tab. Of those, 10 belong to the theme and come as a dark and light pair. The scrollbar's 2 don't, and stay neutral whatever the theme, so a saved theme leaves them out.

Terminal:

- `background`, `foreground`, `cursor`.

Chrome:

- `dialog_background`, `dialog_foreground`: the pop-out dialogs.

- `menu_background`, `menu_foreground`: the menu bar and its dropdowns.

- `gutter`: chrome without any interactive element, such as the strip the dialog's tabs are on. It's recessed against the panel in both modes.
	- Halfway between it and `dialog_background` is the shade under the dialog's scrolling rows, darker than the still bands around them, the search box's and the footer's. It isn't editable on its own.

Attention:

- `highlight`: marks several things at once, including the live pane's ring, slider handles, revert icons, and the default button. It stays calm because it is everywhere.

- `focus`: marks the one element the keyboard is on. It's more vivid than `highlight`, and well away from it in hue.

Scrollbar, outside the theme:

- `scrollbar_thumb`, `scrollbar_trough`: shown in the dialog as Scrollbar handle and Track, at the end of the palette. Their row says they aren't part of the theme, since everything above them is. The minimap's marker and its own bar take them too, so they still matter with the scrollbar switched off.

Rules that go with them:

- Don't collapse `highlight` and `focus` back into one color. They mean different things.

- Chrome defaults are neutral and shared by every built-in theme. A theme may override them, but a terminal palette that repainted the menu bar would fight the desktop.

- Any 2 colors drawn on each other need a contrast check rather than a taste check. A harmonious pair of hues can share a luminance and become unreadable.

## Keyboard

- The shell gets the keystroke unless the interface has a specific claim on it. When in doubt, it goes to the shell.

- Program shortcuts take Ctrl+Shift where the plain Ctrl form belongs to the shell. Plain Ctrl is used only where nothing sensible would want it.
	- Ctrl+Shift+C copy, Ctrl+Shift+V paste, Ctrl+Shift+F find.
	- Ctrl+Shift+T new tab, Ctrl+Shift+W or Ctrl+F4 close tab, Ctrl+Shift+N new window.
	- Ctrl+PageUp and Ctrl+PageDown walk the tabs, and with Shift they move the tab along.
	- Ctrl+Plus, Ctrl+Minus, and Ctrl+0 size the font for this session.
	- Ctrl+, opens Settings. F11 is fullscreen.

- Panes take Alt+Shift chords and Alt+arrows, as in Windows Terminal.
	- Alt+Shift+Plus splits right, Alt+Shift+Minus splits down, and Alt+Shift+W closes the pane.
	- Alt+arrows move to the pane that way. Of 2 the same distance off, the one the last move came from wins, then the top or left one.

- On macOS the program's chords are Command ones, Apple's standard shortcut where an action has one, as a key and on the menu row. No Ctrl chord is the program's there, so every one goes to the shell.
	- Command+N new window, Command+T new tab, Command+W close tab.
	- Command+C copy, Command+V paste.
	- Command+F find, Command+G find next, Shift+Command+G find previous.
	- Command+Shift+[ and Command+Shift+] walk the tabs. So do Command+PageUp and Command+PageDown, and Shift with those 2 moves the tab along.
	- Command+Plus, Command+Minus, and Command+0 size the font.
	- Command+, opens Settings, Control+Command+F is fullscreen, Command+Q quits. Command+H and Option+Command+H hide, and Command+M minimizes.
	- Command+D splits right and Command+Shift+D splits down, and Command+Option+arrows move between panes, as in iTerm2. Option+Command+W closes the pane, since Command+W closes the tab.
	- Command+click opens a link, and Command held at a press selects a block.
	- Ctrl+click is the right-click, so it opens the right-click menu wherever a right-click does.
	- Nothing typed with Command held goes to the shell, so no Command chord takes a key from it.
	- With no in-window bar, Option plus a letter always goes to the shell.
	- Option types the character it makes, as in Terminal.app. The Option key setting on the Keys tab makes the left Option key, the right one, or both act as Alt instead, sending ESC and the plain key, for shell and editor shortcuts.

- Alt plus a menu title's first letter opens that menu. The Menu key opens the right-click menu on the focused pane.
	- Only Alt alone does it, and the title underlines show only then. With Shift, Ctrl, or Super held too, the letter is some other chord or goes to the shell.

- Every hotkey above can be changed or turned off under `keys:` in the config file, apart from Alt plus a menu title's letter. A menu row shows the first chord bound to its hotkey, so a change shows there too. The Settings dialog's Keys tab lists every one and changes them the same way.

- On a layout that types another script, such as Russian or Arabic, a chord goes by the Latin letter at the same place on a US keyboard. So Ctrl+Shift+C is the C key there too, and the letters that pick a menu row work the same way.
	- Typing isn't changed, and neither is any layout that types Latin letters, such as Dvorak or German.
	- A hotkey set on the Keys tab from such a layout is saved with the Latin letter.

- In an open menu, arrows move, Right enters a submenu, Left leaves one or steps to the next dropdown, Enter picks, Escape closes, and a letter picks the row with it.

- Inside a dialog, Tab and Shift+Tab move focus, Ctrl+Tab and Ctrl+PgUp/PgDn change tab, Enter is OK, and Escape is Cancel. That's true with a field open, too. Enter closes it and takes OK, Escape cancels. Neither takes a second press.
	- A tab's sub-tabs are walked before the next tab, and the macOS chords below take the same walk.
	- A row on the Keys tab waits for a new chord after Enter, Space, or a click on its box, and every key goes to it until one comes. Escape leaves the row as it was, and Backspace or Delete on its own turns the hotkey off. A key that would stop typing at the shell is refused, with what it needs held. A chord another hotkey had, set or by default, comes off that one, and its row says where the chord went. So a save never leaves a clash for the launch to report.
	- On macOS Command+Shift+[ and ] change tab, and so do Command+PgUp/PgDn. Ctrl+Tab moves focus like Tab, since Command+Tab belongs to the system.
	- Ctrl+F goes to the search box, Command+F on macOS. In it, Up and Down walk the list of matches and Enter goes to the one picked. Escape empties the box first, and is Cancel only once the box is empty. While the box is empty it is outside the Tab walk, as the tabs are.
	- A text box on macOS takes the Mac's own keys: Command+C, X, V, and A, Option to move or erase by words, Command+Left and Right for either end, and Command+Backspace to erase to the start.

- A tab being renamed is a text box too, with the same keys as one in a dialog. Its right-click menu has Cut, Copy, Paste, Delete, and Select all. While it is up, Copy, Paste, and Paste selection on any menu act on the name.

- A text, color, or number box opens with its value selected as soon as focus arrives, by key or by click, so typing replaces it.

- In a number box, Up and Down step the value by a hundredth of its range, or a tenth with Shift held, whether the box is open or only focused. Left and Right move the caret while it is open, and step the value while it isn't.
	- On a log slider the step is that share of the track, so it is the same ratio anywhere along it, and never less than 1 for a whole number.
	- A step never takes a value further past the slider's end than it already is. Up stops at the end, and Down from a typed number steps down from that number.

- Every action reachable by mouse should be reachable by keyboard, and the reverse doesn't have to be true. Direct manipulation is the standing exception. Dragging a divider, reordering a tab or a shell, dragging the minimap marker, and renaming a tab in place have no keyboard equivalent today.

- A key that goes to a dialog never also goes to the terminal underneath.

## Known deviations

Things the built interface does differently from the rules above. Each is a small work item rather than a design question.

- `Copy on select` is at the bottom of the Cursor tab, which isn't where its subject is. It was asked for there and a test pins it, so it stays until that changes.

- On macOS the auto-copy switches show their state only in the Edit menu, rather than at a glance as the in-window bar shows them elsewhere. The bar's dimming of them while the window is in the background doesn't have a counterpart there either.

- The right-click menu no longer offers Fullscreen or Window frame, so with the menu bar hidden they are reachable only by F11 or by putting the bar back. That's acceptable while Menu bar stays on that menu, but it's worth another look if the bar is ever hidden by default. A hidden bar is saved now, so new windows open without it too.

- `Gaussian [ugly]` says out loud that it is the worse option, which no other control does. It is the baseline the other 3 scrim functions are compared against, and the label was asked for.

- The About box pads its `Key: value` lines with extra spaces, which don't line anything up in a proportional font. It's cosmetic, and the text `--about` prints has it too.

- The Silk tab made 8, one past the ceiling above, before Appearance took in 4 tabs and left 6 at the top level. Its subject is what the look costs, which is a stretch over 3 sections: the profile, text readability, and the scrolling feel. It was put first because the profile governs most of what is under it. Emptying those sections out left the Text tab with only the font, and the Movement tab with only the wheel, the scrollbar, and the minimap.

- The Keys tab makes 9. No other tab's subject takes in the hotkeys. Down the left, the list adds its own width to the panel, set by its widest entry.

- The Tab text template's flyover runs well past 3 sentences. It's the one place the dialog lists the macros, and a list of them can't be cut down to prose.

- Program makes 10, and 7 at the top level, which is the ceiling. It has what the program does as a whole rather than how a window looks: running in tmux, then Resource use.

- The tmux switch's flyover runs well past 3 sentences. It lists the pros and the cons of running in tmux, and the cons are what its warning mark is for.

## Copyright and license

> Copyright © 2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]\
> Licensed under the [Creative Commons Attribution 4.0 International License](https://creativecommons.org/licenses/by/4.0/) (CC BY 4.0).\
> This document is provided as is, without warranty of any kind.
