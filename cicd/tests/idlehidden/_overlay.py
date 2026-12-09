#!/usr/bin/env python3

##	- Purpose:
##		Maps an override-redirect window over part of DISPLAY and holds it there, as a screen locker does over each monitor, raising it again every half second as lockers do. A piece of idlehidden/run.bash.
##	- Syntax: _overlay.py <x> <y> <width> <height> <seconds held>
##	- Exit: 0 shown and taken down, 2 bad arguments or no python-xlib.
##	- History: At bottom of file.

##	Copyright © 2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]
##	SPDX-License-Identifier: GPL-2.0-or-later

import sys
import time

try:
	from Xlib import X, display
except ImportError:
	sys.exit(2)

if len(sys.argv) != 6:
	sys.exit(2)
try:
	x, y, w, h = (int(a) for a in sys.argv[1:5])
	held = float(sys.argv[5])
except ValueError:
	sys.exit(2)
disp = display.Display()
screen = disp.screen()
win = screen.root.create_window(x, y, w, h, 0, screen.root_depth, X.InputOutput, X.CopyFromParent, background_pixel=screen.black_pixel, override_redirect=True)
win.map()
# a locker keeps itself on top, since a window manager raising a frame puts it above
end = time.monotonic() + held
while time.monotonic() < end:
	win.raise_window()
	disp.sync()
	time.sleep(0.5)
win.destroy()
disp.sync()


##	History:
##		- 20261208: Created.
