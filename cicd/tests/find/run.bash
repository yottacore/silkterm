#!/usr/bin/env bash

##	- Purpose:
##		Opens Find in the real program under xfwm4 on the private display, and
##		drives it by keyboard over 500 lines of output:
##			- It opens over the terminal's top right, tied to it but not modal.
##			- Enter selects the match, up in the scrollback, and Escape closes
##			  Find and leaves it selected, read back by a copy and a paste.
##			- Neither goes to a clipboard on its own, with Copy on select on.
##			- Find previous on the Edit menu searches again with Find closed.
##			- The terminal takes typing while Find is up.
##			- A menu left open in the terminal closes when Find gets the focus.
##			- A desktop hotkey closes neither that menu nor a tab rename, and
##			  leaves the row the arrow keys picked.
##			- Settings blocks Find as it does the terminal.
##			- The program ends cleanly with Find open.
##	- Syntax: run.bash [--bin PATH]   (default: the debug build, then release)
##	- Exit: 0 passed, 1 a check failed, 3 nothing ran (no binary, display,
##	  window manager, xdotool, or xprop).
##	- Test ID: dgyne
##	- History: At bottom of file.

##	Copyright © 2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]
##	SPDX-License-Identifier: GPL-2.0-or-later

set -euo pipefail
meDir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "${meDir}/../../.." && pwd)"
headless="${root}/cicd/utility/gui-headless.bash"

bin=""
while (($#)); do case "${1}" in
	--bin) bin="${2-}"; shift 2 ;;
	-h|--help) sed -n '/^##	- Purpose:/,/^##	- History:/p' "${BASH_SOURCE[0]}" | sed 's/^##	\{0,1\}//'; exit 0 ;;
	*) echo "unknown option: ${1} (try --help)" >&2; exit 2 ;;
esac; done
if [[ -z "${bin}" ]]; then
	targetDir="${CARGO_TARGET_DIR:-target}"
	[[ "${targetDir}" == /* ]] || targetDir="${root}/${targetDir}"
	for candidate in "${targetDir}/debug/silkterm" "${targetDir}/release/silkterm"; do
		if [[ -x "${candidate}" ]]; then bin="${candidate}"; break; fi
	done
fi
if [[ -z "${bin}" || ! -x "${bin}" ]]; then echo "  skip: no SilkTerm binary (build it first, or pass --bin)"; exit 3; fi
echo "  binary: ${bin}"
for tool in Xvfb xfwm4 xdotool xprop; do
	if ! command -v "${tool}" >/dev/null 2>&1; then echo "  skip: no ${tool}"; exit 3; fi
done
if [[ ! -x "${headless}" ]]; then echo "  skip: no gui-headless.bash"; exit 3; fi

# shellcheck source=cicd/tests/_testdir.bash
source "${meDir}/../_testdir.bash"; fTestDir_Use

failures=0
fCheck(){ local -r what="${1}"; shift; if "${@}"; then echo "  ok   ${what}"; else echo "  FAIL ${what}"; failures=$((failures + 1)); fi; }

work="$(mktemp -d "${SILKTERM_TEST_DIR}/find.XXXXXX")"
appPid=""; startedDisplay=0
fCleanup(){
	local -r rc="${1}"
	if [[ -n "${appPid}" ]]; then fStopOurs "${appPid}"; fi
	if ((startedDisplay)); then "${headless}" stop >/dev/null 2>&1 || true; fi
	local pid; for pid in $(fLeftovers); do kill "${pid}" 2>/dev/null || true; done
	if [[ "${rc}" == 0 ]]; then fTestDir_Rm "${work}" || true; fi
	fTestDir_End "${rc}"
}
trap 'fCleanup $?' EXIT

## Only the process launched here, and only while it is still this binary.
fStopOurs(){
	local -r pid="${1}"
	local want exe
	want="$(realpath -e "${bin}" 2>/dev/null || true)"
	exe="$(realpath -e "/proc/${pid}/exe" 2>/dev/null || true)"
	if [[ -z "${want}" || "${exe}" != "${want}" ]]; then return 0; fi
	kill "${pid}" 2>/dev/null || true
	local _
	for _ in {1..20}; do kill -0 "${pid}" 2>/dev/null || return 0; sleep 0.1; done
	kill -9 "${pid}" 2>/dev/null || true
}

## Anything still running from this run's folder, by the folder in its command line.
fLeftovers(){
	local dir pid
	local -a args
	for dir in /proc/[0-9]*; do
		pid="${dir#/proc/}"
		[[ "${pid}" == "$$" || "${pid}" == "${BASHPID}" ]] && continue
		mapfile -d '' args 2>/dev/null <"${dir}/cmdline" || continue
		[[ "${args[*]}" == *"${work}/"* ]] && echo "${pid}"
	done
	return 0
}

export CICD_HEADLESS_DISPLAY="${CICD_HEADLESS_DISPLAY:-:98}"
display="${CICD_HEADLESS_DISPLAY}"
auth="/tmp/cicd-gui-headless-${USER:-$(id -un)}/Xauthority-${display#:}"
status="$("${headless}" status 2>/dev/null || true)"
if [[ "${status}" == *"no Xvfb"* ]]; then
	if ! "${headless}" start --wm >/dev/null 2>&1; then echo "  skip: the display on ${display} did not start"; exit 3; fi
	startedDisplay=1
fi
fX(){ DISPLAY="${display}" XAUTHORITY="${auth}" "${@}"; }
if ! fX xprop -root _NET_SUPPORTING_WM_CHECK 2>/dev/null | grep -qF 'window id'; then
	echo "  skip: no window manager on ${display}"; exit 3
fi

home="${work}/home"
mkdir -p "${home}"
printf '%s\n' 'performance:' $'\tautomatic: false' $'\tprofile: "custom"' 'window:' $'\tremember_per_monitor: false' $'\thide_single_tab: false' $'\ttitle_shows_tab: true' \
	'wallpaper:' $'\tenabled: false' 'shell:' $'\tcopy_on_select: true' >"${work}/config.shcl"
## What reaches the shell is what cat writes down.
printf '%s\n' 'i=1; while [ $i -le 500 ]; do echo "row $i end"; i=$((i + 1)); done' "exec cat >'${work}/got.txt'" >"${work}/scene.sh"

DISPLAY="${display}" XAUTHORITY="${auth}" env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET -u SESSION_MANAGER -u TMUX -u TMUX_PANE -u SILKTERM_SOCKET \
	LIBGL_ALWAYS_SOFTWARE=1 HOME="${home}" XDG_CONFIG_HOME="${home}/.config" XDG_DATA_HOME="${home}/.local/share" \
	XDG_CACHE_HOME="${home}/.cache" XDG_RUNTIME_DIR="${home}" \
	"${bin}" --config "${work}/config.shcl" --pixel-width 900 --pixel-height 600 --shell "/bin/sh ${work}/scene.sh" >/dev/null 2>"${work}/said.txt" &
appPid=$!

fOurs(){ fX xdotool search --onlyvisible --pid "${appPid}" 2>/dev/null | sort -n || true; }
main=""
for _ in {1..150}; do main="$(fOurs | head -n 1 || true)"; [[ -n "${main}" ]] && break; sleep 0.2; done
if [[ -z "${main}" ]]; then echo "  FAIL a window came up"; tail -n 20 "${work}/said.txt" | sed 's/^/    /'; exit 1; fi
echo "  ok   a window came up"
sleep 2
fActivate(){ fX xdotool windowactivate --sync "${1}" 2>/dev/null || true; sleep 0.5; }
fKey(){ fX xdotool key --clearmodifiers "${@}"; sleep 0.3; }
fType(){ fX xdotool type --clearmodifiers --delay 30 "${1}"; sleep 0.3; }
## The window of ours with this name, once it's up.
fNamed(){ local w=""; for _ in {1..100}; do w="$(fX xdotool search --all --onlyvisible --pid "${appPid}" --name "^${1}\$" 2>/dev/null | head -n 1 || true)"; [[ -n "${w}" ]] && break; sleep 0.1; done; echo "${w}"; }
fUp(){ fOurs | grep -qx "${1}"; }
fNoFind(){ [[ -z "$(fX xdotool search --all --onlyvisible --pid "${appPid}" --name '^Find$' 2>/dev/null || true)" ]]; }
fGone(){ local _; for _ in {1..50}; do fUp "${1}" || return 0; sleep 0.1; done; return 1; }
fGot(){ local _; for _ in {1..50}; do [[ "$(tail -n 1 "${work}/got.txt" 2>/dev/null)" == "${1}" ]] && return 0; sleep 0.1; done; return 1; }

fActivate "${main}"
fKey ctrl+shift+f
find="$(fNamed Find)"
fCheck "Find opened" test -n "${find}"
if [[ -z "${find}" ]]; then tail -n 20 "${work}/said.txt" | sed 's/^/    /'; exit 1; fi
sleep 1
fProp(){ fX xprop -id "${1}" "${2}" 2>/dev/null || true; }
fTransient(){ [[ "$(fProp "${find}" WM_TRANSIENT_FOR)" == *"# $(printf '0x%x' "${main}")" ]]; }
fNotModal(){ local state; state="$(fProp "${find}" _NET_WM_STATE)"; [[ "${state}" == *SKIP_TASKBAR* && "${state}" != *MODAL* ]]; }
fCheck "transient for the terminal window" fTransient
fCheck "off the taskbar, and not modal" fNotModal
fCorner(){
	local X=0 Y=0 WIDTH=0
	eval "$(fX xdotool getwindowgeometry --shell "${main}")"
	local -r right=$((X + WIDTH)) top="${Y}" middle=$((X + WIDTH / 2))
	eval "$(fX xdotool getwindowgeometry --shell "${find}")"
	((X + WIDTH <= right && X + WIDTH > middle && Y >= top && Y < top + 100))
}
fCheck "at the terminal's top right" fCorner

## Row 123 is some 350 rows up, and "end" with it shows the copy is the match alone.
fType "row 123"; fKey Return; fKey Escape
fCheck "Escape closed Find" fGone "${find}"
if command -v xclip >/dev/null 2>&1; then
	fUncopied(){ [[ "$(fX timeout 5 xclip -o -selection "${1}" 2>/dev/null || true)" != *"row 123"* ]]; }
	fCheck "the match isn't in the primary selection" fUncopied primary
	fCheck "nor in the clipboard" fUncopied clipboard
else
	echo "  note: no xclip, so what Find leaves in the clipboards isn't checked"
fi
fActivate "${main}"
fKey ctrl+shift+c; fKey ctrl+shift+v; fKey Return
fCheck "the match was selected, and still is with Find closed" fGot "row 123"

## A click drops the selection, and the clipboard gets something else, so what's
## pasted can only be what the menu's search selected.
if command -v xclip >/dev/null 2>&1; then
	fX xdotool mousemove --window "${main}" 300 300 click 1; sleep 0.3
	printf 'stale' | fX xclip -i -selection clipboard >/dev/null 2>&1
	fKey ctrl+shift+c; fKey ctrl+shift+v; fKey Return
	fCheck "a click leaves nothing selected" fGot "stale"
	fKey alt+e; fKey v
	fKey ctrl+shift+c; fKey ctrl+shift+v; fKey Return
	fCheck "Find previous on the Edit menu finds it with Find closed" fGot "row 123"
	fCheck "and doesn't open Find" fNoFind
fi

fKey ctrl+shift+f
find="$(fNamed Find)"
fCheck "Find opened again" test -n "${find}"
sleep 1
fActivate "${main}"
fType "typed under"; fKey Return
fCheck "the terminal takes typing with Find open" fGot "typed under"
fCheck "and Find is still up" fUp "${find}"

## The letters of pwd pick Paste and other rows of a menu left open.
fX xdotool mousemove --window "${main}" 200 300 click 3; sleep 0.5
fActivate "${find}"
fActivate "${main}"
fType "pwd"; fKey Return
fCheck "a menu left open closed with the focus, and typing after goes to the shell" fGot "pwd"

## A hotkey takes the keyboard for a moment and no window gets the focus. No row
## has a z, so a menu that stayed open eats the line, and Escape closes it.
fMenu(){ fX xdotool mousemove --window "${main}" 200 300 click 3; sleep 0.5; }
fLacks(){ ! grep -q "${1}" "${work}/got.txt"; }
if python3 -c 'import Xlib' 2>/dev/null; then
	tabY=45
	fHotkey(){ fX python3 "${meDir}/_hotkey.py" "${@}" 2>/dev/null; sleep 0.3; }
	fActivate "${main}"; fMenu
	fCheck "a hotkey took the keyboard" fHotkey
	fType "z"; fKey Return; fKey Escape
	fType "after hotkey"; fKey Return
	fCheck "typing goes to the shell once Escape closes the menu" fGot "after hotkey"
	fCheck "a hotkey left the menu open" fLacks '^z$'
	## The pointer rests off the menu, so a menu that went back to it pastes nothing.
	fX xdotool mousemove --window "${main}" 500 500; sleep 0.3
	fKey alt+e; fKey Down; fKey Down
	fHotkey
	fKey Return; sleep 0.3; fKey Return
	fCheck "a hotkey left the row the arrow keys picked" fGot "row 123"
	fX xdotool mousemove --window "${main}" 60 "${tabY}" click --repeat 2 --delay 80 1; sleep 0.3
	fType "na"
	fHotkey
	fType "me"; fKey Return; sleep 0.3
	fNamedTab(){ [[ "$(fProp "${main}" _NET_WM_NAME)" == *' - name"' ]]; }
	fCheck "a hotkey left a tab rename open" fNamedTab
	fMenu
	fHotkey "${find}"
	fActivate "${main}"
	fType "pwd again"; fKey Return
	fCheck "a menu closes when the focus moves while the keyboard is held" fGot "pwd again"
else
	echo "  note: no python-xlib, so a hotkey over an open menu isn't checked"
fi

## The right-click that brings the focus back opens a menu, and that one has to
## stay. No row has a z, so an open menu eats the line.
fActivate "${find}"
fX xdotool mousemove --window "${main}" 200 300 click 3; sleep 0.8
fType "zz"; fKey Return
fKey Escape
fType "after"; fKey Return
fCheck "typing goes to the shell once Escape closes a menu" fGot "after"
fAte(){ ! grep -q zz "${work}/got.txt"; }
fCheck "a menu opened by the click that gave the focus back stayed open" fAte

fActivate "${main}"
fKey alt+f; fKey s
settings="$(fNamed Settings)"
fCheck "Settings opened over Find, from the File menu" test -n "${settings}"
sleep 1
fActivate "${find}"
fKey Escape
sleep 0.5
fCheck "Find takes no keys under Settings" fUp "${find}"
fActivate "${settings}"
fKey Escape
fCheck "Settings closed" fGone "${settings}"
fActivate "${find}"
fKey Escape
fCheck "and then Find closes" fGone "${find}"

## The shell ends with Find still up, which nothing else can do to a dialog.
## Find takes the focus as it opens, and the menu it came from closes with that.
fActivate "${main}"
fKey alt+e; fKey f
find="$(fNamed Find)"
fCheck "Find opened from the Edit menu" test -n "${find}"
sleep 1
fActivate "${main}"
fKey ctrl+d
for _ in {1..100}; do kill -0 "${appPid}" 2>/dev/null || break; sleep 0.1; done
ended="still running"
if ! kill -0 "${appPid}" 2>/dev/null; then ended=0; wait "${appPid}" || ended=$?; appPid=""; fi
fCheck "the program ends cleanly with Find open (${ended})" test "${ended}" == 0

if ((failures)); then
	echo "  got:"; tail -n 5 "${work}/got.txt" 2>/dev/null | sed 's/^/      /' || true
	echo "  said:"; tail -n 20 "${work}/said.txt" 2>/dev/null | sed 's/^/      /' || true
	echo "${failures} failed"; exit 1
fi
echo "all passed"

##	History:
##		- 20261221 JC: Created.
##		- 20261221 JC: The clipboards, and the Edit menu with Find closed.
##		- 20261222 JC: A menu left open, and Find and Settings from the menus.
##		- 20261222 JC: A menu opened by the click that gives the focus back.
##		- 20261222 JC: A hotkey over an open menu and a tab rename.
##		- 20261222 JC: The row picked by the arrow keys through a hotkey.
