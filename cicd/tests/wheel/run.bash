#!/usr/bin/env bash

##	- Purpose:
##		The wheel and the touchpad, from the compositor to the program in the
##		pane. Runs the real program on headless sway and checks:
##			- A program that takes the mouse gets one report per line a
##			  touchpad moves, one per notch, and none for a sideways scroll.
##			- On the alt screen, the arrow keys go by the same count, with 3
##			  to a notch.
##			- Over the tab strip, right and left page opposite ways, and a
##			  touchpad moves one tab per line's height.
##	- Syntax: run.bash [--bin PATH]   (default: the debug build, then release)
##	- Exit: 0 passed, 1 a check failed, 3 nothing ran (no binary, sway,
##	  wtype, python3, or software Vulkan).
##	- Test ID: dgyrm
##	- History: At bottom of file.

##	Copyright © 2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]
##	SPDX-License-Identifier: GPL-2.0-or-later

set -euo pipefail
meDir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "${meDir}/../../.." && pwd)"
lvp="/usr/share/vulkan/icd.d/lvp_icd.json"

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
for tool in sway swaymsg wtype python3; do
	if ! command -v "${tool}" >/dev/null 2>&1; then echo "  skip: no ${tool}"; exit 3; fi
done
if [[ ! -f "${lvp}" ]]; then echo "  skip: no software Vulkan (${lvp})"; exit 3; fi

# shellcheck source=cicd/tests/_testdir.bash
source "${meDir}/../_testdir.bash"; fTestDir_Use

failures=0
fCheck(){ local -r what="${1}"; shift; if "${@}"; then echo "  ok   ${what}"; else echo "  FAIL ${what}"; failures=$((failures + 1)); fi; }

work="$(mktemp -d "${SILKTERM_TEST_DIR}/wheel.XXXXXX")"
## A socket path has to fit in 108 bytes.
runDir="${work}/run"
shortRun=""
if ((${#runDir} > 70)); then shortRun="$(mktemp -d /tmp/silkwheel.XXXXXX)"; runDir="${shortRun}"; else mkdir -m 700 "${runDir}"; fi
appPid=""; swayPid=""; ptrPid=""; kbdPid=""
fCleanup(){
	local -r rc="${1}"
	if [[ -n "${appPid}" ]]; then fStopOurs "${appPid}"; fi
	if [[ -n "${kbdPid}" ]]; then kill "${kbdPid}" 2>/dev/null || true; wait "${kbdPid}" 2>/dev/null || true; fi
	if [[ -n "${ptrPid}" ]]; then exec 7>&- || true; kill "${ptrPid}" 2>/dev/null || true; wait "${ptrPid}" 2>/dev/null || true; fi
	if [[ -n "${swayPid}" ]]; then kill "${swayPid}" 2>/dev/null || true; wait "${swayPid}" 2>/dev/null || true; fi
	if [[ -n "${shortRun}" && "${shortRun}" == /tmp/silkwheel.* ]]; then fSafeRm "${shortRun}" || true; fi
	if ((rc == 0)); then fTestDir_Rm "${work}" || true; fi
	fTestDir_End "${rc}"
}
trap 'fCleanup $?' EXIT

## Only the process launched here, and only while it is still this binary: the
## repo path says silkterm, and a dogfood copy may be running.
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

cat >"${work}/sway.conf" <<'EOF'
output HEADLESS-1 resolution 1280x800 position 0 0 scale 1
xwayland disable
default_border none
EOF
env -u DISPLAY -u WAYLAND_DISPLAY -u WAYLAND_SOCKET -u SWAYSOCK XDG_RUNTIME_DIR="${runDir}" \
	WLR_BACKENDS=headless WLR_HEADLESS_OUTPUTS=1 WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 \
	sway -c "${work}/sway.conf" >"${work}/sway.log" 2>&1 &
swayPid=$!
sock=""
for _ in {1..50}; do
	sock="$(find "${runDir}" -maxdepth 1 -name 'sway-ipc.*.sock' -print -quit 2>/dev/null || true)"
	[[ -n "${sock}" && -S "${runDir}/wayland-1" ]] && break
	sleep 0.1
done
if [[ -z "${sock}" ]]; then echo "  skip: sway did not start"; exit 3; fi
wl=(env -u DISPLAY XDG_RUNTIME_DIR="${runDir}" WAYLAND_DISPLAY=wayland-1 SWAYSOCK="${sock}")
## The seat has no devices, so a virtual keyboard and pointer are added. The
## keyboard stays for the whole run, since only a focused window tells a tab it
## got the focus.
"${wl[@]}" wtype -s 600000 &
kbdPid=$!
mkfifo "${work}/ptr.in"
"${wl[@]}" python3 -I "${meDir}/../monwl/_vpointer.py" 1280 800 <"${work}/ptr.in" >"${work}/ptr.out" 2>"${work}/ptr.err" &
ptrPid=$!
exec 7>"${work}/ptr.in"
for _ in {1..50}; do grep -q '^ready$' "${work}/ptr.out" 2>/dev/null && break; sleep 0.1; done
if ! grep -q '^ready$' "${work}/ptr.out"; then echo "  skip: no virtual pointer: $(cat "${work}/ptr.err")"; exit 3; fi
fPtr(){  ## fPtr <command...>, back once the compositor has it
	local -i before; before="$(grep -c '^ok$' "${work}/ptr.out" || true)"
	echo "${*}" >&7
	local _
	for _ in {1..50}; do (($(grep -c '^ok$' "${work}/ptr.out" || true) > before)) && return 0; sleep 0.02; done
	echo "  the pointer did not answer: ${*}"; return 1
}

cfgHome="${work}/home/.config"
mkdir -p "${cfgHome}/silkterm" "${work}/tabs"
printf '%s\n' 'performance:' $'\tautomatic: false' $'\tprofile: "custom"' 'wallpaper:' $'\tenabled: false' \
	'scroll:' $'\talt_scroll_lines: 3' >"${cfgHome}/silkterm/config.shcl"

tabs=()
for i in {1..24}; do tabs+=(--new-tab="h${i}" --title "tab ${i}" --shell "python3 -I ${meDir}/_wheel.py ${work}/tabs t${i}"); done
"${wl[@]}" LIBGL_ALWAYS_SOFTWARE=1 VK_ICD_FILENAMES="${lvp}" VK_LAYER_MESSAGE_ID_FILTER=VUID-vkCmdCopyBufferToImage-pRegions-00173 \
	HOME="${work}/home" XDG_CONFIG_HOME="${cfgHome}" XDG_DATA_HOME="${work}/home/.local/share" XDG_CACHE_HOME="${work}/home/.cache" \
	XDG_STATE_HOME="${work}/home/.local/state" \
	"${bin}" --title "tab 0" --shell "python3 -I ${meDir}/_wheel.py ${work}/tabs t0" "${tabs[@]}" >/dev/null 2>"${work}/said.txt" &
appPid=$!
log="${work}/tabs/t0.log"
for _ in {1..150}; do [[ -s "${log}" && -s "${work}/tabs/t24.log" ]] && break; sleep 0.1; done
if [[ ! -s "${log}" ]]; then echo "  FAIL the window never started its program"; exit 1; fi
sleep 1
cell="$(head -n 1 "${log}")"
echo "    a line is ${cell} px"
if ((cell < 5)); then echo "  FAIL the program wasn't told a size in pixels"; exit 1; fi

## The window goes by the mode it last drew, so notches down are sent until one
## comes through the new way. Then one up: once that's in, so are all the others.
fMode(){  ## fMode <escapes> <what a notch down sends then> <and one up>
	local -i from; from="$(wc -c <"${log}")"
	printf '%b' "${1}" >"${work}/tabs/mode.new"; mv "${work}/tabs/mode.new" "${work}/tabs/mode"
	fSent(){ tail -c "+$((from + 1))" "${log}" | grep -aqE "${1}"; }
	local _
	for _ in {1..75}; do fPtr notch 0 1; sleep 0.2; fSent "${2}" && break; done
	fPtr notch 0 -1
	for _ in {1..75}; do fSent "${3}" && return 0; sleep 0.2; done
	echo "  FAIL the window never took the mode"; exit 1
}
size=0
fQuiet(){ local -i now; size=-1; while sleep 0.4; now="$(wc -c <"${log}")"; ((now != size)); do size="${now}"; done; }  ## leaves the log's length in size
## What the wheel has sent the program since <size>, as "<count> <what>".
fGot(){  ## fGot <size>
	tail -c "+$((${1} + 1))" "${log}" | python3 -I -c '
import collections, re, sys
got = re.findall(rb"\x1b\[<(\d+);|\x1b[\[O]([A-D])", sys.stdin.buffer.read())
print(", ".join(f"{n} {what}" for what, n in collections.Counter((a or b).decode() for a, b in got).items()) or "nothing")'
}
## A busy box can be seconds behind, so it waits for what should come, then for
## anything past it.
fIs(){  ## fIs <what> <want> <pointer command>...
	fQuiet
	local -i from="${size}"
	local one _
	for one in "${@:3}"; do fPtr "${one}"; done
	for _ in {1..40}; do [[ "$(fGot "${from}")" == "${2}" ]] && break; sleep 0.2; done
	fQuiet
	local got; got="$(fGot "${from}")"
	fCheck "${1}: ${2}, got ${got}" test "${got}" == "${2}"
}
fTimes(){ local i; for ((i = 0; i < ${2}; i++)); do steps+=("${1}"); done; }  ## fTimes <pointer command> <count>, into steps

lines=$((120 / cell))
steps=(); fTimes "swipe 0 -2" 60; up=("${steps[@]}")
steps=(); fTimes "swipe 0 2" 60; down=("${steps[@]}")
steps=(); fTimes "swipe 6 0" 20; fTimes "swipe -6 0" 20; across=("${steps[@]}")

fPtr move 300 400
fMode '\e[?1000h\e[?1006h' '\[<65;' '\[<64;'
fIs "mouse: 120 px up, 2 at a time" "${lines} 64" "${up[@]}"
fIs "mouse: 120 px down" "${lines} 65" "${down[@]}"
fIs "mouse: sideways" "nothing" "${across[@]}" "notch 1 0" "notch -1 0"
fIs "mouse: a notch up" "1 64" "notch 0 -1"
fIs "mouse: 3 notches down at once" "3 65" "notch 0 3"
fMode '\e[?1000l\e[?1006l\e[?1049h' '[[O]B' '[[O]A'
fIs "arrow keys: 120 px up, 2 at a time" "${lines} A" "${up[@]}"
fIs "arrow keys: 120 px down" "${lines} B" "${down[@]}"
fIs "arrow keys: sideways" "nothing" "${across[@]}" "notch 1 0" "notch -1 0"
fIs "arrow keys: a notch up" "3 A" "notch 0 -1"

## The first tab on the strip's page is told it has the focus once clicked.
fFirst(){  ## fFirst <what> <tab> <pointer command>...
	local one tab got=""
	for one in "${@:3}"; do fPtr "${one}"; done
	sleep 0.5
	local -A before=()
	for tab in "${work}"/tabs/t*.log; do before["${tab}"]="$(grep -aoF $'\e[I' "${tab}" | wc -l || true)"; done
	fPtr down; fPtr up
	local _
	for _ in {1..30}; do
		for tab in "${work}"/tabs/t*.log; do
			if (($(grep -aoF $'\e[I' "${tab}" | wc -l || true) > before["${tab}"])); then got="$(basename "${tab}" .log)"; break 2; fi
		done
		sleep 0.1
	done
	fCheck "tab strip: ${1}: ${2} is first, got ${got:-none}" test "${got}" == "${2}"
}
fPtr move 25 40
fFirst "4 notches right" t4 "notch 1 0" "notch 1 0" "notch 1 0" "notch 1 0"
fFirst "2 notches left" t2 "notch -1 0" "notch -1 0"
fFirst "3 notches down at once" t5 "notch 0 3"
fFirst "a notch up" t4 "notch 0 -1"
steps=(); fTimes "swipe 2 0" "$(((cell * 5 / 2) / 2))"
fFirst "2 and a half lines' height to the right" t6 "${steps[@]}"

if ((failures)); then echo "  ${failures} wheel check(s) failed"; exit 1; fi
echo "  wheel OK"

##	History:
##		- 20261221 JC: Created.
