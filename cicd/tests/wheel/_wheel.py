#!/usr/bin/env python3

##	- Purpose:
##		The program in each tab of wheel/run.bash, not a test of its own. Appends
##		what the terminal sends it to <folder>/<name>.log, after a first line with
##		the height of a line in pixels. When <folder>/mode changes, the first tab's
##		writes that text to the terminal.
##	- Syntax: _wheel.py <folder> <name>

##	Copyright © 2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]
##	SPDX-License-Identifier: GPL-2.0-or-later

import fcntl
import os
import select
import struct
import sys
import termios
import tty
from pathlib import Path

folder, name = Path(sys.argv[1]), sys.argv[2]
mode = folder / "mode"
tty.setraw(0)
os.write(1, b"\x1b[?1004h")
rows, _, _, high = struct.unpack("4H", fcntl.ioctl(0, termios.TIOCGWINSZ, bytes(8)))
seen = ""
with (folder / f"{name}.log").open("ab", buffering=0) as log:
	log.write(f"{high // rows}\n".encode())
	while True:
		want = mode.read_text() if name == "t0" and mode.exists() else ""
		if want != seen:
			seen = want
			os.write(1, want.encode())
		if select.select([0], [], [], 0.05)[0]:
			got = os.read(0, 65536)
			if not got:
				break
			log.write(got)

##	History:
##		- 20261221 JC: Created.
