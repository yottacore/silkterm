#!/usr/bin/env bash

##	- Purpose:
##		Shift+drags a pane in the real program, under xfwm4 on the private
##		display. Each pane keeps writing down its own size:
##			- A drop on another pane trades the 2 places.
##			- A drag whose tab changed on the way is dropped, and the pane under
##			  the release still follows a window resize.
##			- So is one that left its tab and came back, and one whose shell ended.
##	- Syntax: run.bash [--bin PATH]   (default: the debug build, then release)
##	- Exit: 0 passed, 1 a check failed, 3 nothing ran (no binary, display,
##	  window manager, xdotool, xprop, or stty).
##	- Test ID: dgyvc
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
for tool in Xvfb xfwm4 xdotool xprop stty; do
	if ! command -v "${tool}" >/dev/null 2>&1; then echo "  skip: no ${tool}"; exit 3; fi
done
if [[ ! -x "${headless}" ]]; then echo "  skip: no gui-headless.bash"; exit 3; fi

# shellcheck source=cicd/tests/_testdir.bash
source "${meDir}/../_testdir.bash"; fTestDir_Use

failures=0
fCheck(){ local -r what="${1}"; shift; if "${@}"; then echo "  ok   ${what}"; else echo "  FAIL ${what}"; failures=$((failures + 1)); fi; }

work="$(mktemp -d "${SILKTERM_TEST_DIR}/panedrag.XXXXXX")"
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
printf '%s\n' 'performance:' $'\tautomatic: false' $'\tprofile: "custom"' 'window:' $'\tremember_per_monitor: false' \
	'wallpaper:' $'\tenabled: false' >"${work}/config.shcl"
## A pane writes its size until its .end file is there, and then its shell exits.
# shellcheck disable=SC2016 # the pane's shell expands it
printf '%s\n' 'me="${0%.sh}"; until [ -e "${me}.end" ]; do stty size >"${me}.new" && mv "${me}.new" "${me}.size"; sleep 0.1; done' >"${work}/a.sh"
cp "${work}/a.sh" "${work}/b.sh"
cp "${work}/a.sh" "${work}/c.sh"

## a is 30% and b is 70% of the first tab, and c has the second.
DISPLAY="${display}" XAUTHORITY="${auth}" env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET -u SESSION_MANAGER -u TMUX -u TMUX_PANE -u SILKTERM_SOCKET \
	LIBGL_ALWAYS_SOFTWARE=1 HOME="${home}" XDG_CONFIG_HOME="${home}/.config" XDG_DATA_HOME="${home}/.local/share" \
	XDG_CACHE_HOME="${home}/.cache" XDG_RUNTIME_DIR="${home}" \
	"${bin}" --config "${work}/config.shcl" --pixel-width 900 --pixel-height 600 \
	--tab=main --pane=main --shell "/bin/sh ${work}/a.sh" --new-pane --right --size=70% --shell "/bin/sh ${work}/b.sh" \
	--new-tab --shell "/bin/sh ${work}/c.sh" >/dev/null 2>"${work}/said.txt" &
appPid=$!

main=""
for _ in {1..150}; do main="$(fX xdotool search --onlyvisible --pid "${appPid}" 2>/dev/null | sort -n | head -n 1 || true)"; [[ -n "${main}" ]] && break; sleep 0.2; done
if [[ -z "${main}" ]]; then echo "  FAIL a window came up"; tail -n 20 "${work}/said.txt" | sed 's/^/    /'; exit 1; fi
echo "  ok   a window came up"
sleep 2
fX xdotool windowactivate --sync "${main}" 2>/dev/null || true; sleep 0.5

fSize(){ cat "${work}/${1}.size" 2>/dev/null || true; }
fCols(){ local size; size="$(fSize "${1}")"; echo "${size#* }"; }
## Up to 5 s for a pane's size to be this, or to be anything but this.
fIs(){  local _; for _ in {1..50}; do [[ "$(fSize "${1}")" == "${2}" ]] && return 0; sleep 0.1; done; return 1; }
fNot(){ local _; for _ in {1..50}; do [[ "$(fSize "${1}")" != "${2}" ]] && return 0; sleep 0.1; done; return 1; }
fTo(){ fX xdotool mousemove --window "${main}" "${1}" "${2}"; sleep 0.2; }
## Shift+press at x, moved a little, with the button left down.
fGrab(){
	fTo "${1}" 300
	fX xdotool keydown shift; sleep 0.1
	fX xdotool mousedown 1; sleep 0.1
	fX xdotool keyup shift
	fTo "$((${1} + 20))" 320
}
fDrop(){ fTo "${1}" 300; fX xdotool mouseup 1; sleep 0.3; }
## Without --clearmodifiers, which lets go of the mouse button too.
fKey(){ fX xdotool key "${@}"; sleep 0.4; }
fWindow(){ fX xdotool windowsize "${main}" "${1}" "${2}"; sleep 0.3; }

a="$(fSize a)"; b="$(fSize b)"
fCheck "a is the narrow one (${a} and ${b})" test "$(fCols a)" -lt "$(fCols b)"
fGrab 100; fDrop 600
fCheck "a drop on b trades their places" fIs a "${b}"
fCheck "both ways" fIs b "${a}"

## a is on the right now
a="$(fSize a)"
fGrab 600
fKey ctrl+Next; fKey ctrl+Prior
fDrop 100
sleep 0.5
fCheck "a drag that left its tab and came back moves nothing" test "$(fSize a)" == "${a}"

fGrab 600
fKey ctrl+Next
fDrop 500
c="$(fSize c)"
fWindow 1100 700
fCheck "after a tab change under the drag, the other tab's pane follows a resize" fNot c "${c}"

fKey ctrl+Prior
fGrab 700
b="$(fSize b)"
touch "${work}/a.end"
fCheck "a's shell ended, and b took its room" fNot b "${b}"
fDrop 500
b="$(fSize b)"
fWindow 900 600
fCheck "after a shell ends under the drag, the pane left follows a resize" fNot b "${b}"
fCheck "the program is still up" kill -0 "${appPid}"

if ((failures)); then
	echo "  sizes: a $(fSize a), b $(fSize b), c $(fSize c)"
	echo "  said:"; tail -n 20 "${work}/said.txt" 2>/dev/null | sed 's/^/      /' || true
	echo "${failures} failed"; exit 1
fi
echo "all passed"

##	History:
##		- 20261222 JC: Created.
