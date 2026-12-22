#!/usr/bin/env python3

##	- Purpose:
##		Holds the keyboard on DISPLAY for a moment and lets it go, as a volume
##		key or another program's desktop hotkey does. With a window ID it moves
##		the focus there while it holds on, as Alt+Tab does. A piece of
##		find/run.bash.
##	- Syntax: _hotkey.py [window ID]
##	- Exit: 0 held and let go, 1 the grab was refused, 2 bad arguments or no
##	  python-xlib.
##	- History: At bottom of file.

##	Copyright © 2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]
##	SPDX-License-Identifier: GPL-2.0-or-later

import sys
import time

try:
	from Xlib import X, display
except ImportError:
	sys.exit(2)

if len(sys.argv) > 2:
	sys.exit(2)
try:
	window = int(sys.argv[1], 0) if len(sys.argv) == 2 else None
except ValueError:
	sys.exit(2)
disp = display.Display()
got = disp.screen().root.grab_keyboard(False, X.GrabModeAsync, X.GrabModeAsync, X.CurrentTime)
disp.sync()
if got != X.GrabSuccess:
	sys.exit(1)
time.sleep(0.4)
if window is not None:
	disp.set_input_focus(window, X.RevertToParent, X.CurrentTime)
	disp.sync()
	time.sleep(0.4)
disp.ungrab_keyboard(X.CurrentTime)
disp.sync()


##	History:
##		- 20261222: Created.
