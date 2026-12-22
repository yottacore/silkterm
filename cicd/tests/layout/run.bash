#!/usr/bin/env bash

##	- Purpose:
##		Presses keys by their place in the real program, under xfwm4 on the
##		private display, with the display set to one keyboard layout after
##		another, and reads the bytes the shell gets:
##			- On Russian, Greek, Hebrew, and Arabic, Ctrl on the C and D keys
##			  sends what it does on US, and Alt+Shift+F sends the Latin letter.
##			- With nothing held, the C key types the layout's own letter.
##			- German and Dvorak keep their own places.
##			- On Russian, Ctrl+Shift+F opens Find, and Alt+F then S opens
##			  Settings from the File menu.
##			- On Russian, Ctrl+C is the same with Caps Lock on. A tab rename
##			  types Cyrillic, and its Ctrl+A and its menu go by the place.
##			- On Greek, AltGr still types the euro sign.
##	- Syntax: run.bash [--bin PATH]   (default: the debug build, then release)
##	- Exit: 0 passed, 1 a check failed, 3 nothing ran (no binary, display,
##	  window manager, setxkbmap, xdotool, or xprop).
##	- Test ID: dgywn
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
for tool in Xvfb xfwm4 setxkbmap xdotool xprop; do
	if ! command -v "${tool}" >/dev/null 2>&1; then echo "  skip: no ${tool}"; exit 3; fi
done
if [[ ! -x "${headless}" ]]; then echo "  skip: no gui-headless.bash"; exit 3; fi

# shellcheck source=cicd/tests/_testdir.bash
source "${meDir}/../_testdir.bash"; fTestDir_Use

failures=0
fCheck(){ local -r what="${1}"; shift; if "${@}"; then echo "  ok   ${what}"; else echo "  FAIL ${what}"; failures=$((failures + 1)); fi; }

work="$(mktemp -d "${SILKTERM_TEST_DIR}/layout.XXXXXX")"
appPid=""; startedDisplay=0; layoutSet=0
fCleanup(){
	local -r rc="${1}"
	if [[ -n "${appPid}" ]]; then fStopOurs "${appPid}"; fi
	if ((startedDisplay)); then "${headless}" stop >/dev/null 2>&1 || true; elif ((layoutSet)); then fX setxkbmap us 2>/dev/null || true; fi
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
## Raw, so a control byte is written down rather than acted on.
printf '%s\n' 'stty raw -echo' "exec cat >'${work}/got.txt'" >"${work}/scene.sh"

## A fresh window for each layout, since that is what a person starts with.
main=""
fOpen(){
	local -r layout="${1}"
	fX setxkbmap "${@}"; layoutSet=1
	: >"${work}/got.txt"
	DISPLAY="${display}" XAUTHORITY="${auth}" env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET -u SESSION_MANAGER -u TMUX -u TMUX_PANE -u SILKTERM_SOCKET \
		LIBGL_ALWAYS_SOFTWARE=1 HOME="${home}" XDG_CONFIG_HOME="${home}/.config" XDG_DATA_HOME="${home}/.local/share" \
		XDG_CACHE_HOME="${home}/.cache" XDG_RUNTIME_DIR="${home}" \
		"${bin}" --config "${work}/config.shcl" --pixel-width 900 --pixel-height 600 --shell "/bin/sh ${work}/scene.sh" >/dev/null 2>"${work}/said.txt" &
	appPid=$!
	main=""
	local _; for _ in {1..150}; do main="$(fX xdotool search --onlyvisible --pid "${appPid}" 2>/dev/null | sort -n | head -n 1 || true)"; [[ -n "${main}" ]] && break; sleep 0.2; done
	if [[ -z "${main}" ]]; then echo "  FAIL a window came up on ${layout}"; tail -n 20 "${work}/said.txt" | sed 's/^/    /'; exit 1; fi
	sleep 1.5
	fX xdotool windowactivate --sync "${main}" 2>/dev/null || true
	sleep 0.4
}
fClose(){ fStopOurs "${appPid}"; wait "${appPid}" 2>/dev/null || true; appPid=""; }
## By keycode, since xdotool moves keys around to type a name the layout lacks.
fPlace(){ local key; for key in "${@}"; do fX xdotool key "${key}"; sleep 0.15; done; }
fBytes(){ od -An -v -tx1 "${work}/got.txt" | tr -s ' \n' ' ' | sed 's/^ //; s/ $//'; }
fGot(){ local _; for _ in {1..30}; do [[ "$(fBytes)" == "${1}" ]] && return 0; sleep 0.1; done; echo "       got: $(fBytes)"; return 1; }
fTitled(){ local _ got=""; for _ in {1..30}; do got="$(fX xdotool getwindowname "${main}" 2>/dev/null || true)"; [[ "${got}" == *" - ${1}" ]] && return 0; sleep 0.1; done; echo "       title: ${got}"; return 1; }
fNamed(){ local w=""; for _ in {1..50}; do w="$(fX xdotool search --all --onlyvisible --pid "${appPid}" --name "^${1}\$" 2>/dev/null | head -n 1 || true)"; [[ -n "${w}" ]] && break; sleep 0.1; done; [[ -n "${w}" ]]; }

## 54 is the C key, 40 D, 41 F, and 39 S. Ctrl+C, Ctrl+D, Alt+Shift+F, then a plain C.
while read -r layout variant want; do
	args=("${layout}"); [[ "${variant}" == "-" ]] || args+=(-variant "${variant}")
	fOpen "${args[@]}"
	fPlace ctrl+54 ctrl+40 alt+shift+41 54
	fCheck "${layout} ${variant}: ${want}" fGot "${want}"
	if [[ "${layout}" == gr ]]; then
		fPlace 108+26
		fCheck "gr: AltGr+E types the euro sign" fGot "${want} e2 82 ac"
	fi
	if [[ "${layout}" == ru ]]; then
		fPlace 66 ctrl+54 66
		fCheck "ru: Ctrl+C with Caps Lock on" fGot "${want} 03"
		## the tab is under the menu bar, and its close button comes near once the name is short. 54, 40, and 41 type 3 letters, Ctrl+A or the menu's Select all takes the lot, and 36 is Enter. The titles are in bytes, since \u needs a UTF-8 locale.
		fX xdotool mousemove --window "${main}" 20 45 click --repeat 2 --delay 80 1; sleep 0.5
		fPlace 54 40 ctrl+38 41 40 36
		fCheck "ru: a tab rename types Cyrillic, and Ctrl+A selects it" fTitled $'\xd0\xb0\xd0\xb2'
		fX xdotool mousemove --window "${main}" 20 45 click --repeat 2 --delay 80 1; sleep 0.5
		fPlace 54 shift+76 38 40 36
		fCheck "ru: A in the rename's menu is Select all" fTitled $'\xd0\xb2'
		fCheck "ru: the shell got none of it" fGot "${want} 03"
		fPlace ctrl+shift+41
		fCheck "ru: Ctrl+Shift+F opens Find" fNamed Find
		fPlace Escape; sleep 0.5
		fX xdotool windowactivate --sync "${main}" 2>/dev/null || true; sleep 0.4
		fPlace alt+41 39
		fCheck "ru: Alt+F, then S, opens Settings" fNamed Settings
	fi
	fClose
done <<-'EOF'
	us - 03 04 1b 46 63
	ru - 03 04 1b 46 d1 81
	gr - 03 04 1b 46 cf 88
	il - 03 04 1b 46 d7 91
	ara - 03 04 1b 46 d8 a4
	de - 03 04 1b 46 63
	us dvorak 0a 05 1b 55 6a
EOF

if ((failures)); then
	echo "  said:"; tail -n 20 "${work}/said.txt" 2>/dev/null | sed 's/^/      /' || true
	echo "${failures} failed"; exit 1
fi
echo "all passed"

##	History:
##		- 20261222 JC: Created.
