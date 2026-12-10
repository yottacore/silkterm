#!/usr/bin/env python3

##	- Purpose:
##		Maps an override-redirect window over part of DISPLAY and holds it there, as a screen locker does over each monitor, raising it again every half second as lockers do. Prints "up" once it's mapped. A piece of idlehidden/run.bash.
##		The kind is what it is:
##			- plain: black and opaque, as a locker's (the default).
##			- inputonly: draws nothing, as a keyboard and mouse sharing tool's over the whole screen.
##			- argb: a 32-bit visual, fully clear, as under a compositor.
##			- shaped: cut to a shape with a strip out of the middle.
##			- translucent: plain, with an opacity of a half.
##	- Syntax: _overlay.py <x> <y> <width> <height> <seconds held> [kind]
##	- Exit: 0 shown and taken down, 2 bad arguments or no python-xlib, 3 no 32-bit visual for argb.
##	- History: At bottom of file.

##	Copyright © 2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]
##	SPDX-License-Identifier: GPL-2.0-or-later

import sys
import time

try:
	from Xlib import X, Xatom, display
	from Xlib.ext import shape
except ImportError:
	sys.exit(2)

if len(sys.argv) not in (6, 7):
	sys.exit(2)
try:
	x, y, w, h = (int(a) for a in sys.argv[1:5])
	held = float(sys.argv[5])
except ValueError:
	sys.exit(2)
kind = sys.argv[6] if len(sys.argv) == 7 else "plain"
if kind not in ("plain", "inputonly", "argb", "shaped", "translucent"):
	sys.exit(2)
disp = display.Display()
screen = disp.screen()
if kind == "inputonly":
	win = screen.root.create_window(x, y, w, h, 0, 0, X.InputOnly, X.CopyFromParent, override_redirect=True)
elif kind == "argb":
	visual = next((v.visual_id for d in screen.allowed_depths if d.depth == 32 for v in d.visuals), None)
	if visual is None:
		sys.exit(3)
	cmap = screen.root.create_colormap(visual, X.AllocNone)
	win = screen.root.create_window(x, y, w, h, 0, 32, X.InputOutput, visual, background_pixel=0, border_pixel=0, colormap=cmap, override_redirect=True)
else:
	win = screen.root.create_window(x, y, w, h, 0, screen.root_depth, X.InputOutput, X.CopyFromParent, background_pixel=screen.black_pixel, override_redirect=True)
if kind == "shaped":
	# all but a strip down the middle
	half = w // 2
	win.shape_rectangles(shape.SO.Set, shape.SK.Bounding, X.Unsorted, 0, 0, [(0, 0, half - 10, h), (half + 10, 0, w - half - 10, h)])
if kind == "translucent":
	win.change_property(disp.intern_atom("_NET_WM_WINDOW_OPACITY"), Xatom.CARDINAL, 32, [0x7FFFFFFF])
win.map()
disp.sync()
print("up", flush=True)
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
##		- 20261209: Kinds that might be seen through.
