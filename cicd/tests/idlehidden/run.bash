#!/usr/bin/env bash

##	- Purpose:
##		Launches 7 windows of the real program on the private display under xfwm4 with 2 desktops, each printing 5 lines a second. All but one are unfocused. "Minutes when hidden" is 1 and "Minutes otherwise" 240, except where said.
##			- One moved to the other desktop lets its device go after about a minute, though it never stops printing.
##			- So does one minimized.
##			- So does the focused one, under an override-redirect window, as a screen locker's.
##			- One on the other desktop with "Minutes when hidden" at 5 and "Minutes otherwise" at 1 lets go after about a minute too, the shorter of the 2.
##			- One left on screen keeps its device.
##			- So does one left on screen whose desktop number isn't the current one, as a window manager with a workspace per monitor leaves the other monitor's windows.
##			- So does one under override-redirect windows that draw nothing or might be seen through: InputOnly, a 32-bit visual, shaped, and half opaque.
##		Then the first comes back to this desktop.
##			- It takes its device back on its own, since what it printed while away is due.
##	- Syntax: run.bash [--bin PATH]   (default: the debug build, then release)
##	- Exit: 0 passed, 1 a check failed, 3 nothing ran (no binary, display, window manager, dash, xdotool, xprop, xlogo, or python-xlib).
##	- Test ID: dgc25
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
for tool in Xvfb xdotool xprop xlogo xfwm4 dash; do
	if ! command -v "${tool}" >/dev/null 2>&1; then echo "  skip: no ${tool}"; exit 3; fi
done
if [[ ! -x "${headless}" ]]; then echo "  skip: no gui-headless.bash"; exit 3; fi
if ! python3 -I -c 'import Xlib' 2>/dev/null; then echo "  skip: no python-xlib"; exit 3; fi
dash="$(command -v dash)"

# shellcheck source=cicd/tests/_testdir.bash
source "${meDir}/../_testdir.bash"; fTestDir_Use

failures=0
fCheck(){ local -r what="${1}"; shift; if "${@}"; then echo "  ok   ${what}"; else echo "  FAIL ${what}"; failures=$((failures + 1)); fi; }

names=(desk mini lock short shown wsmon ghost)
work="$(mktemp -d "${SILKTERM_TEST_DIR}/idlehidden.XXXXXX")"
declare -A pidOf=() win=() releasedAt=()
logoPid=""; overPid=""; ghostPids=(); startedDisplay=0
fCleanup(){
	local -r rc="${1}"
	local name
	for name in "${names[@]}"; do [[ -z "${pidOf[${name}]:-}" ]] || fStopOurs "${pidOf[${name}]}"; done
	if [[ -n "${logoPid}" ]]; then kill "${logoPid}" 2>/dev/null || true; fi
	if [[ -n "${overPid}" ]]; then kill "${overPid}" 2>/dev/null || true; fi
	local pid
	for pid in "${ghostPids[@]}"; do kill "${pid}" 2>/dev/null || true; done
	if ((startedDisplay)); then "${headless}" stop >/dev/null 2>&1 || true; fi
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

export CICD_HEADLESS_DISPLAY="${CICD_HEADLESS_DISPLAY:-:98}"
display="${CICD_HEADLESS_DISPLAY}"
auth="/tmp/cicd-gui-headless-${USER:-$(id -un)}/Xauthority-${display#:}"
status="$("${headless}" status 2>/dev/null || true)"
if [[ "${status}" == *"no Xvfb"* ]]; then
	if ! "${headless}" start --wm >/dev/null 2>&1; then echo "  skip: the display on ${display} did not start"; exit 3; fi
	startedDisplay=1
fi
fX(){ DISPLAY="${display}" XAUTHORITY="${auth}" "${@}"; }
if ! fX xprop -root _NET_SUPPORTING_WM_CHECK 2>/dev/null | grep -q 'window id'; then echo "  skip: no window manager on ${display}"; exit 3; fi
fX xdotool set_num_desktops 2 2>/dev/null || true
fX xdotool set_desktop 0 2>/dev/null || true
sleep 0.5

## No blink, wallpaper, minimap, or rating run, so nothing but the idle release changes a window. The waits are the settings' own, since SILK_IDLE_SECS would stand in for both and hide which one was taken.
fConfig(){ printf '%s\n' 'performance:' $'\tautomatic: false' $'\tprofile: "custom"' 'window:' $'\tremember_per_monitor: false' $'\tidle_release: true' $'\tidle_release_hidden_min: '"${1}" $'\tidle_release_min: '"${2}" 'cursor:' $'\tblink: false' 'wallpaper:' $'\tenabled: false' 'scroll:' $'\tminimap:' $'\t\tenabled: false'; }
printf '%s\n' 'while :; do date; sleep 0.2; done' >"${work}/prints.sh"

## One window, with a home and a config of its own. Its stderr goes to `<name>.said`.
fLaunch(){
	local -r name="${1}" hidden="${2}" otherwise="${3}" home="${work}/${1}"
	mkdir -p "${home}"
	fConfig "${hidden}" "${otherwise}" >"${home}/config.shcl"
	DISPLAY="${display}" XAUTHORITY="${auth}" env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET -u TMUX -u TMUX_PANE -u XDG_CONFIG_HOME -u XDG_CACHE_HOME -u XDG_DATA_HOME -u SILKTERM_SOCKET -u SILK_IDLE_SECS \
		LIBGL_ALWAYS_SOFTWARE=1 HOME="${home}" XDG_RUNTIME_DIR="${home}" SILK_IDLEDBG=1 \
		"${bin}" --config "${home}/config.shcl" --shell "${dash} ${work}/prints.sh" --pixel-width 400 --pixel-height 250 >/dev/null 2>"${work}/${name}.said" &
	pidOf[${name}]=$!
}
fLaunch desk 1 240
fLaunch mini 1 240
fLaunch lock 1 240
fLaunch short 5 1
fLaunch shown 1 240
fLaunch wsmon 1 240
fLaunch ghost 1 240

## Laid out apart, so only the overlay covers the one under it.
declare -A spot=([desk]="20 40" [mini]="520 40" [lock]="1020 40" [short]="20 500" [shown]="520 500" [wsmon]="20 780" [ghost]="1020 500")
for _ in {1..60}; do
	for name in "${names[@]}"; do
		[[ -n "${win[${name}]:-}" ]] && continue
		win[${name}]="$(fX xdotool search --all --pid "${pidOf[${name}]}" --name 'SilkTerm' 2>/dev/null | head -n 1 || true)"
	done
	up=0; for name in "${names[@]}"; do [[ -z "${win[${name}]:-}" ]] || up=$((up + 1)); done
	((up == ${#names[@]})) && break
	sleep 0.25
done
## Moved once xfwm4 has placed them, since its placement undoes a move made at the map. On a busy box a window can map after the move, so each is moved until it stays.
fNear(){ local -r name="${1}"; local x y pos; read -r x y <<<"${spot[${name}]}"; pos="$(fX xdotool getwindowgeometry "${win[${name}]}" 2>/dev/null | sed -n 's/^ *Position: \([0-9-]*\),\([0-9-]*\).*/\1 \2/p' || true)"; [[ -n "${pos}" ]] && (( ${pos% *} >= x && ${pos% *} <= x + 40 && ${pos#* } >= y && ${pos#* } <= y + 60 )); }
for _ in {1..10}; do
	sleep 1
	placed=0
	for name in "${names[@]}"; do
		[[ -z "${win[${name}]:-}" ]] && continue
		if fNear "${name}"; then placed=$((placed + 1)); continue; fi
		# shellcheck disable=SC2086 # two numbers, split on purpose
		fX xdotool windowmove --sync "${win[${name}]}" ${spot[${name}]} 2>/dev/null || true
	done
	((placed == up)) && break
done

## Another window takes the focus. xlogo sets no _NET_WM_PID, so it is found by its class.
DISPLAY="${display}" XAUTHORITY="${auth}" xlogo -geometry 300x200+1400+600 >/dev/null 2>&1 &
logoPid=$!
logo=""; active=""; unfocused=0
for _ in {1..20}; do
	sleep 0.5
	[[ -n "${logo}" ]] || logo="$(fX xdotool search --classname "^xlogo$" 2>/dev/null | tail -n 1 || true)"
	[[ -n "${logo}" ]] || continue
	## each SilkTerm first, so every one hears it lost focus, whichever xfwm4 focused as they mapped
	for name in "${names[@]}"; do [[ -z "${win[${name}]:-}" ]] || fX xdotool windowactivate --sync "${win[${name}]}" 2>/dev/null || true; done
	fX xdotool windowactivate "${logo}" 2>/dev/null || true
	active="$(fX xdotool getactivewindow 2>/dev/null || true)"
	if [[ -n "${active}" && "${active}" == "${logo}" ]]; then unfocused=1; break; fi
done
## The one the locker comes up over has the focus, since a locker can come up over a window that is never told it lost it.
lockFocused=0
if [[ -n "${win[lock]:-}" ]]; then
	fX xdotool windowactivate --sync "${win[lock]}" 2>/dev/null || true
	[[ "$(fX xdotool getactivewindow 2>/dev/null || true)" == "${win[lock]}" ]] && lockFocused=1
fi
fX xdotool mousemove 1600 1000 2>/dev/null || true
sleep 1

## Out of sight, each its own way. The overlay is well over the window and its frame.
[[ -z "${win[desk]:-}" ]] || fX xdotool set_desktop_for_window "${win[desk]}" 1 2>/dev/null || true
[[ -z "${win[short]:-}" ]] || fX xdotool set_desktop_for_window "${win[short]}" 1 2>/dev/null || true
[[ -z "${win[mini]:-}" ]] || fX xdotool windowminimize "${win[mini]}" 2>/dev/null || true
DISPLAY="${display}" XAUTHORITY="${auth}" python3 -I "${meDir}/_overlay.py" 980 0 520 400 120 >/dev/null 2>&1 &
overPid=$!
## Seen, each its own way. The window manager's own desktop stays 0, so the window stays mapped where it is, as one on another monitor's workspace.
[[ -z "${win[wsmon]:-}" ]] || fX xprop -id "${win[wsmon]}" -f _NET_WM_DESKTOP 32c -set _NET_WM_DESKTOP 1 2>/dev/null || true
for kind in inputonly argb shaped translucent; do
	DISPLAY="${display}" XAUTHORITY="${auth}" python3 -I "${meDir}/_overlay.py" 1000 460 440 340 120 "${kind}" >"${work}/ghost-${kind}.up" 2>&1 &
	ghostPids+=($!)
done
hiddenAt=${SECONDS}

fReleased(){ [[ "$(fX xprop -id "${win[${1}]}" _NET_WM_NAME 2>/dev/null || true)" == *"(resource conservation mode)"* ]]; }
giveUp=$((hiddenAt + 100))
while ((SECONDS < giveUp)); do
	left=0
	for name in desk mini lock short; do
		[[ -n "${releasedAt[${name}]:-}" || -z "${win[${name}]:-}" ]] && continue
		if fReleased "${name}"; then releasedAt[${name}]=$((SECONDS - hiddenAt)); else left=$((left + 1)); fi
	done
	((left == 0)) && break
	sleep 0.5
done
## long enough past the minute that a window wrongly taken as hidden would have let go
while ((SECONDS < hiddenAt + 80)); do sleep 0.5; done
shownKept=0; [[ -n "${win[shown]:-}" ]] && ! fReleased shown && shownKept=1
wsmonKept=0; [[ -n "${win[wsmon]:-}" ]] && ! fReleased wsmon && wsmonKept=1
ghostKept=0; [[ -n "${win[ghost]:-}" ]] && ! fReleased ghost && ghostKept=1
## what the 2 checks above stand on
wsmonHeld=0
if [[ -n "${win[wsmon]:-}" ]] && fX xwininfo -id "${win[wsmon]}" 2>/dev/null | grep -q 'IsViewable' && [[ "$(fX xprop -id "${win[wsmon]}" _NET_WM_DESKTOP 2>/dev/null || true)" == *"= 1" ]]; then wsmonHeld=1; fi
ghostsUp=0; for kind in inputonly argb shaped translucent; do grep -qx up "${work}/ghost-${kind}.up" 2>/dev/null && ghostsUp=$((ghostsUp + 1)); done

## Back on this desktop, it should take its device back without being touched.
backOnReturn=0
if [[ -n "${releasedAt[desk]:-}" ]]; then
	fX xdotool set_desktop_for_window "${win[desk]}" 0 2>/dev/null || true
	for _ in {1..20}; do fReleased desk || { backOnReturn=1; break; }; sleep 0.5; done
fi

fInTime(){ [[ -n "${releasedAt[${1}]:-}" ]] && ((releasedAt[${1}] >= 45 && releasedAt[${1}] <= 90)); }
fCheck "all ${#names[@]} windows came up" test "${up}" = "${#names[@]}"
fCheck "each went where it was moved" test "${placed}" = "${up}"
fCheck "another window took the focus" test "${unfocused}" = 1
fCheck "then the one under the locker took it" test "${lockFocused}" = 1
fCheck "on the other desktop, it lets go after about a minute while printing (${releasedAt[desk]:-never} s)" fInTime desk
fCheck "minimized, the same (${releasedAt[mini]:-never} s)" fInTime mini
fCheck "focused, under an override-redirect window, the same (${releasedAt[lock]:-never} s)" fInTime lock
fCheck "hidden with Minutes otherwise the shorter, it takes that (${releasedAt[short]:-never} s)" fInTime short
fCheck "the one left on screen keeps its device" test "${shownKept}" = 1
fCheck "one left mapped on screen with another desktop's number stayed that way" test "${wsmonHeld}" = 1
fCheck "and keeps its device" test "${wsmonKept}" = 1
fCheck "all 4 see-through override-redirect windows came up" test "${ghostsUp}" = 4
fCheck "the one under them keeps its device" test "${ghostKept}" = 1
fCheck "back on this desktop, it takes its device back on its own" test "${backOnReturn}" = 1

if ((failures)); then
	echo "  active ${active:-none}, xlogo ${logo:-none}, top of the stack:"
	fX xwininfo -root -children 2>/dev/null | sed -n '/children:/,$p' | sed -n '2,8p' || true
	for name in "${names[@]}"; do echo "  ${name} (${win[${name}]:-none}) at $(fX xwininfo -id "${win[${name}]:-0}" 2>/dev/null | sed -n 's/^ *-geometry //p' || true) said:"; sed 's/^/      /' "${work}/${name}.said" 2>/dev/null | tail -n 15 || true; done
	echo "${failures} failed"; exit 1
fi
echo "all passed"

##	History:
##		- 20261208: Created.
##		- 20261209: A window on screen with another desktop's number, and one under override-redirect windows that might be seen through.
