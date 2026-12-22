#!/usr/bin/env bash

##	- Purpose:
##		Hygiene the installers and the headless rig have to keep: no secret on a
##		command line, no plain-http redirect, no adopting a directory somebody
##		else made in a shared temp folder, no token file left behind, and a menu
##		launcher that still works from a path with a space in it.
##		The last two run install.bash for real, against a stand-in release served
##		by a curl on PATH, in a scratch home and temp folder.
##	- Test ID: dcbdz
##	- History: At bottom of file.

##	Copyright © 2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]
##	SPDX-License-Identifier: GPL-2.0-or-later

set -euo pipefail
meDir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=cicd/tests/_testdir.bash
source "${meDir}/../_testdir.bash"; fTestDir_Use
root="$(cd "${meDir}/../../.." && pwd)"

failures=0
fCheck(){ local -r what="${1}"; shift; if "${@}"; then echo "  ok   ${what}"; else echo "  FAIL ${what}"; failures=$((failures + 1)); fi; }

fAbsent(){ ! grep -Eq -e "${1}" -- "${2}" </dev/null; }
fPresent(){ grep -Eq -e "${1}" -- "${2}" </dev/null; }

fCheck "the token is never a curl argument" \
	fAbsent '(-H|--header)[= ]"?Authorization' "${root}/install.bash"
fCheck "https is pinned across redirects (curl)" \
	fPresent '\-\-proto-redir' "${root}/install.bash"
fCheck "https is pinned (wget)" \
	fPresent '\-\-https-only' "${root}/install.bash"
fCheck "the ps1 does not adopt an existing temp directory" \
	fAbsent 'New-Item -ItemType Directory -Force -Path \$tmpDir' "${root}/install.ps1"
## The line above only knows one spelling. This runs install.ps1's own step.
if command -v pwsh >/dev/null 2>&1; then
	fCheck "the ps1's temp folder step refuses a folder already there" \
		pwsh -NoProfile -File "${meDir}/tempdir.ps1" -Installer "${root}/install.ps1"
else
	echo "  skip the ps1's temp folder step (no pwsh)"
fi

## The Windows swap, which only runs there, driven here on plain files.
if command -v pwsh >/dev/null 2>&1; then
	fCheck "the ps1's Windows swap keeps the old program when the new one can't move in" \
		pwsh -NoProfile -File "${meDir}/swapin.ps1" -Installer "${root}/install.ps1"
else
	echo "  skip the ps1's Windows swap (no pwsh)"
fi

## Everything below installs for real. One scratch tree, thrown away at the end.
work="$(mktemp -d)"
trap 'rc=$?; fTestDir_Rm "${work}" || true; fTestDir_End "${rc}"' EXIT

## A stand-in release: for each version, a program that records that it ran
## and a line naming its version, plus the checksums file the installer
## verifies it against. The release list the API returns is written per case.
## fReleaseElf makes each program a copy of sleep instead, since only a running
## binary, not a script, makes a copy over it fail with "text file busy".
fRelease() {
	local dir="${1}" ver; shift
	mkdir -p "${dir}"
	for ver in "${@}"; do
		printf '#!/bin/sh\n#ver %s\nprintf ran > "${HOME}/ran.txt"\n' "${ver}" > "${dir}/silkterm-${ver}-linux-x86_64"
		( cd "${dir}" && sha256sum "silkterm-${ver}-linux-x86_64" > "silkterm-${ver}-sha256sums.txt" )
	done
}
fReleaseElf() {
	local dir="${1}" ver; shift
	mkdir -p "${dir}"
	for ver in "${@}"; do
		{ cat "$(command -v sleep)"; printf '\n#ver %s\n' "${ver}"; } > "${dir}/silkterm-${ver}-linux-x86_64"
		( cd "${dir}" && sha256sum "silkterm-${ver}-linux-x86_64" > "silkterm-${ver}-sha256sums.txt" )
	done
}
relDir="${work}/release"
fRelease "${relDir}" 9.9.9
printf '[{"tag_name":"v9.9.9","draft":false,"prerelease":false}]\n' > "${relDir}/releases.json"

## A curl that returns it. Takes the URL, -o and -w, ignores the rest, and notes
## each --config so the token check can see the file was still passed that way.
## STUB_API_CODE is the status the API returns.
stubDir="${work}/stub"
mkdir -p "${stubDir}"
cat > "${stubDir}/curl" <<'STUB'
#!/usr/bin/env bash
out=""; url=""; fmt=""
while [[ "$#" -gt 0 ]]; do
	case "$1" in
		-o)        out="$2"; shift 2 ;;
		-w)        fmt="$2"; shift 2 ;;
		--config)  echo "config $2" >>"${STUB_LOG}"; shift 2 ;;
		https://*) url="$1"; shift ;;
		*)         shift ;;
	esac
done
code=200
fServe() {
	case "${url}" in
		*/releases\?*) code="${STUB_API_CODE:-200}"; cat "${STUB_DIR}/releases.json" ;;
		*) cat "${STUB_DIR}/${url##*/}" ;;
	esac
}
if [[ -n "${out}" ]]; then fServe >"${out}"; else fServe; fi
[[ -z "${fmt}" ]] || printf '%s' "${code}"
STUB
chmod +x "${stubDir}/curl"

## STUB_UNAME_S stands in for the OS name. Everything else goes to the real uname.
cat > "${stubDir}/uname" <<'STUB'
#!/bin/sh
if [ "${1:-}" = "-s" ] && [ -n "${STUB_UNAME_S:-}" ]; then echo "${STUB_UNAME_S}"; exit 0; fi
for u in /usr/bin/uname /bin/uname; do [ -x "${u}" ] && exec "${u}" "$@"; done
exit 1
STUB
chmod +x "${stubDir}/uname"

## Run an installer in a home and temp folder of its own. $1 is the home, the
## rest are extra environment, and what it printed goes to out.log there.
## INSTALLER is bash or ps1, and STUB_DIR, STUB_API_CODE, and INSTALL_ARGS pick
## the case. Returns the installer's status; install.ps1 run as a script block
## has none, so there an "Error:" line is the failure.
pwshDir="$(dirname "$(readlink -f "$(command -v pwsh 2>/dev/null || echo /nonexistent)")")"
fInstall() {
	local home="${1}" rc=0; shift
	local -a args=() run=() kv=()
	read -r -a args <<<"${INSTALL_ARGS:-}"
	## STUB_BIN has the stand-ins, and BASE_PATH is what comes after it.
	local bin="${STUB_BIN:-${stubDir}}" base="${BASE_PATH:-/usr/bin:/bin}"
	if [[ "${INSTALLER:-bash}" = "ps1" ]]; then
		run=(pwsh -NoProfile -NonInteractive -File "${meDir}/stubrun.ps1" -Installer "${root}/install.ps1")
	elif [[ "${INSTALLER:-bash}" = "bash32" ]]; then
		## The scratch tree is mounted at its own path, so the paths in the
		## release list and the checks below still hold inside the container.
		local e
		for e in "${@}"; do kv+=(-e "${e}"); done
		run=(docker run --rm -i --network none --memory 512m --memory-swap 512m --oom-score-adj 1000
			--label silkterm-test=install -u "$(id -u):$(id -g)"
			-v "${work}:${work}" -v "${root}/install.bash:/install.bash:ro"
			-e HOME="${home}" -e TMPDIR="${home}/.tmp" -e PATH="${bin}:/usr/local/bin:/usr/bin:/bin"
			-e STUB_DIR="${STUB_DIR:-${relDir}}" -e STUB_API_CODE="${STUB_API_CODE:-200}"
			-e STUB_LOG="${home}/.tmp/calls.log" "${kv[@]}" "${bash32Image}" bash /install.bash --yes)
	else
		run=(bash "${root}/install.bash" --yes)
	fi
	mkdir -p "${home}" "${home}/.tmp"
	env -i PATH="${bin}:${base}:${pwshDir}" HOME="${home}" TMPDIR="${home}/.tmp" \
		STUB_DIR="${STUB_DIR:-${relDir}}" STUB_API_CODE="${STUB_API_CODE:-200}" \
		STUB_LOG="${home}/.tmp/calls.log" "${@}" \
		"${run[@]}" "${args[@]}" >"${home}/out.log" 2>&1 || rc=$?
	if [[ "${rc}" = "0" ]] && grep -q '^Error:' "${home}/out.log"; then rc=1; fi
	return "${rc}"
}
fInstalled(){ grep -aqFx "#ver ${2}" "${1}/.local/bin/silkterm" 2>/dev/null; }
fSaid(){ grep -qF -- "${2}" "${1}/out.log"; }
fNotSaid(){ ! grep -qF -- "${2}" "${1}/out.log"; }
fSaidRe(){ grep -qE -- "${2}" "${1}/out.log"; }
## The output starts and ends with a blank line, never has 2 in a row, and has
## one before an error line.
fSpaced(){
	awk 'NR == 1 && $0 != "" { exit 1 } $0 == "" && prev == "" && NR > 1 { exit 1 }
		/^Error:/ && prev != "" { exit 1 } { prev = $0 } END { if (prev != "") exit 1 }' "${1}/out.log"
}

## The token used to be written into a fresh 0700 folder per API call, and the
## cleanup found nothing to remove because the function that made it ran in a
## command substitution.
tokenHome="${work}/tokenhome"
fInstall "${tokenHome}" GITHUB_TOKEN="sekrit-token-42" || true
fCheck "the token file does not outlast the run" \
	test -z "$(find "${tokenHome}/.tmp" -type f -not -name calls.log 2>/dev/null)"
fCheck "and the token was still passed in a file, not on a command line" \
	fPresent '^config ' "${tokenHome}/.tmp/calls.log"

## install.bash's own escaping rule, lifted out of the file so the test can't
## drift from it, against the shared case list.
bad=0
lifted="$(sed -n '/^function fDesktopExec()/,/^}/p' "${root}/install.bash")"
if [[ -z "${lifted}" ]]; then
	echo "    install.bash has no fDesktopExec"
	bad=1
else
	eval "${lifted}"
	while IFS=$'\t' read -r path want; do
		case "${path}" in '' | '#'*) continue ;; esac
		got="$(fDesktopExec "${path}")"
		if [[ "${got}" != "${want}" ]]; then
			echo "    ${path}: wanted ${want}, got ${got}"
			bad=$((bad + 1))
		fi
	done < "${meDir}/desktop-exec-cases.txt"
fi
fCheck "install.bash escapes Exec the way both rule sets read it" test "${bad}" -eq 0

## A menu launcher from a home with a space in it. The desktop entry format splits
## Exec at spaces, so an unquoted path gives an entry the desktop can't load.
spacedHome="${work}/home dir"
fInstall "${spacedHome}" || true
entry="${spacedHome}/.local/share/applications/silkterm.desktop"
if command -v desktop-file-validate >/dev/null 2>&1; then
	fCheck "the launcher written from a spaced home is a valid entry" \
		desktop-file-validate "${entry}"
else
	echo "  skip desktop-file-validate (not installed)"
fi
if command -v gio >/dev/null 2>&1; then
	env -u DISPLAY HOME="${spacedHome}" gio launch "${entry}" >/dev/null 2>&1 || true
	## gio returns before the program has written anything.
	for _ in 1 2 3 4 5 6 7 8 9 10; do [[ -e "${spacedHome}/ran.txt" ]] && break; sleep 0.2; done
	fCheck "and it starts the installed program" test -e "${spacedHome}/ran.txt"
else
	echo "  skip gio launch (not installed)"
fi

## The cases both installers have to get right, run once for each. $1 is bash
## or ps1.
fCases() {
	local kind="${1}" h caseDir rc pid opt entry
	local INSTALLER="${kind}"
	export INSTALLER
	## Which release: the highest version, not the first listed, with drafts
	## skipped and 1.0.0 above its own pre-releases.
	caseDir="${work}/${kind}-rel-order"
	fRelease "${caseDir}" 9.9.9 9.9.9-alpha.2 9.9.8 10.0.0
	printf '%s\n' '[{"tag_name":"v9.9.9-alpha.2","draft":false,"prerelease":true},{"tag_name":"v10.0.0","draft":true,"prerelease":false},{"tag_name":"v9.9.8","draft":false,"prerelease":false},{"tag_name":"v9.9.9","draft":false,"prerelease":false}]' > "${caseDir}/releases.json"
	h="${work}/${kind}-order-stable"
	STUB_DIR="${caseDir}" fInstall "${h}" || true
	fCheck "${kind}: stable takes the highest full release, skipping a draft" fInstalled "${h}" 9.9.9
	h="${work}/${kind}-order-dev"
	STUB_DIR="${caseDir}" INSTALL_ARGS="--release dev" fInstall "${h}" || true
	fCheck "${kind}: dev puts 1.0.0 above 1.0.0-alpha.2" fInstalled "${h}" 9.9.9
	## Windows PowerShell 5.1 hands the API's list over as one object. Read as a
	## list of one, every tag came at once and nothing could be picked.
	if [[ "${kind}" = "ps1" ]]; then
		h="${work}/${kind}-order-one-object"
		STUB_DIR="${caseDir}" fInstall "${h}" STUB_ONE_OBJECT=1 || true
		fCheck "${kind}: a release list handed over as one object still picks the highest" fInstalled "${h}" 9.9.9
	fi

	## Only pre-releases: stable says so and takes the newest, beta10 over beta3.
	caseDir="${work}/${kind}-rel-pre"
	fRelease "${caseDir}" 9.9.9-beta3 9.9.9-beta10
	printf '%s\n' '[{"tag_name":"v9.9.9-beta3","draft":false,"prerelease":true},{"tag_name":"v9.9.9-beta10","draft":false,"prerelease":true}]' > "${caseDir}/releases.json"
	h="${work}/${kind}-pre-only"
	STUB_DIR="${caseDir}" fInstall "${h}" || true
	fCheck "${kind}: with no full release, stable takes the newest pre-release" fInstalled "${h}" 9.9.9-beta10
	fCheck "${kind}: and says it did" fSaid "${h}" "There's no full release yet"

	## An API failure is an error, never "no full release".
	caseDir="${work}/${kind}-rel-500"
	mkdir -p "${caseDir}"
	printf '{"message":"Server Error"}\n' > "${caseDir}/releases.json"
	h="${work}/${kind}-api-500"
	rc=0; STUB_DIR="${caseDir}" STUB_API_CODE=500 fInstall "${h}" || rc=$?
	fCheck "${kind}: a failed API call stops the install" test "${rc}" -ne 0
	fCheck "${kind}: and is not read as no full release" fNotSaid "${h}" "no full release yet"
	fCheck "${kind}: and names the status" fSaidRe "${h}" "Detail:.*500"
	fCheck "${kind}: with one blank line before the error, after the lookup line" fSpaced "${h}"

	## A bad target value says which ones it takes, in the installer's own words.
	h="${work}/${kind}-bad-target"
	if [[ "${kind}" = "ps1" ]]; then opt="-Target x"; else opt="--target x"; fi
	rc=0; INSTALL_ARGS="${opt}" fInstall "${h}" || rc=$?
	fCheck "${kind}: a bad target value stops the install" test "${rc}" -ne 0
	fCheck "${kind}: and names the values it takes" fSaid "${h}" "must be user or system (got 'x')"
	fCheck "${kind}: with one blank line on each side" fSpaced "${h}"

	caseDir="${work}/${kind}-rel-403"
	mkdir -p "${caseDir}"
	printf '{"message":"API rate limit exceeded for 192.0.2.1."}\n' > "${caseDir}/releases.json"
	h="${work}/${kind}-api-403"
	rc=0; STUB_DIR="${caseDir}" STUB_API_CODE=403 fInstall "${h}" || rc=$?
	fCheck "${kind}: a rate-limited API call stops the install" test "${rc}" -ne 0
	fCheck "${kind}: and gives the rate limit hint" fSaid "${h}" "rate limit is exhausted"

	## A download that doesn't match its checksum installs nothing.
	caseDir="${work}/${kind}-rel-badsum"
	fRelease "${caseDir}" 9.9.9
	printf '#tampered\n' >> "${caseDir}/silkterm-9.9.9-linux-x86_64"
	cp "${relDir}/releases.json" "${caseDir}/"
	h="${work}/${kind}-badsum"
	rc=0; STUB_DIR="${caseDir}" fInstall "${h}" || rc=$?
	fCheck "${kind}: a checksum mismatch stops the install" test "${rc}" -ne 0
	fCheck "${kind}: and says so" fSaid "${h}" "checksum mismatch, so nothing was installed"
	fCheck "${kind}: and installs nothing" test ! -e "${h}/.local/bin/silkterm"

	## A re-run with the program current puts back a launcher that went missing,
	## and leaves the program alone.
	h="${work}/${kind}-rerun"
	fInstall "${h}" || true
	rm -f "${h}/.local/share/applications/silkterm.desktop"
	## Missing when the first install failed, which the checks below report.
	touch -d '2001-01-01' "${h}/.local/bin/silkterm" 2>/dev/null || true
	rc=0; fInstall "${h}" || rc=$?
	fCheck "${kind}: a re-run puts back a missing launcher" test -e "${h}/.local/share/applications/silkterm.desktop"
	fCheck "${kind}: without installing the program again" test "$(stat -c %Y "${h}/.local/bin/silkterm")" = "$(date -d '2001-01-01' +%s)"
	fCheck "${kind}: and says so" fSaid "${h}" "Restored what was missing"
	rc=0; fInstall "${h}" || rc=$?
	fCheck "${kind}: with nothing missing, a re-run does nothing" fSaid "${h}" "Already up to date"

	## An upgrade keeps a launcher edited by hand, an added argument included,
	## and rewrites one that names some other program.
	caseDir="${work}/${kind}-rel-edited"
	fRelease "${caseDir}" 9.9.8 9.9.9
	printf '[{"tag_name":"v9.9.8","draft":false,"prerelease":false}]\n' > "${caseDir}/releases.json"
	h="${work}/${kind}-edited"
	entry="${h}/.local/share/applications/silkterm.desktop"
	STUB_DIR="${caseDir}" fInstall "${h}" || true
	sed -i -e 's/^Exec=\(.*\)$/Exec=\1 --hand-edit/' -e 's/^Name=.*/Name=Mine/' "${entry}" 2>/dev/null || true
	printf '[{"tag_name":"v9.9.9","draft":false,"prerelease":false}]\n' > "${caseDir}/releases.json"
	STUB_DIR="${caseDir}" fInstall "${h}" || true
	fCheck "${kind}: an upgrade installs the new program" fInstalled "${h}" 9.9.9
	fCheck "${kind}: and keeps a launcher edited by hand" fPresent '^Name=Mine$' "${entry}"
	fCheck "${kind}: with its added argument" fPresent '^Exec=.* --hand-edit$' "${entry}"
	fCheck "${kind}: and doesn't list it in the plan" fNotSaid "${h}" "Launcher:"
	sed -i 's|^Exec=.*|Exec=/opt/elsewhere/silkterm|' "${entry}" 2>/dev/null || true
	rc=0; STUB_DIR="${caseDir}" fInstall "${h}" || rc=$?
	fCheck "${kind}: a launcher naming some other program is rewritten" fPresent "^Exec=\"${h}/.local/bin/silkterm\"\$" "${entry}"
	fCheck "${kind}: and the plan says so" fSaid "${h}" "Launcher:"

	## A launcher that wraps the program in sh -c, or names it bare, is kept on
	## upgrade. One naming another program whose name only starts the same is
	## still rewritten.
	caseDir="${work}/${kind}-rel-wrapped"
	fRelease "${caseDir}" 9.9.7 9.9.8 9.9.9
	printf '[{"tag_name":"v9.9.7","draft":false,"prerelease":false}]\n' > "${caseDir}/releases.json"
	h="${work}/${kind}-wrapped"
	entry="${h}/.local/share/applications/silkterm.desktop"
	STUB_DIR="${caseDir}" fInstall "${h}" || true
	sed -i "s|^Exec=.*|Exec=sh -c \"${h}/.local/bin/silkterm --x\"|" "${entry}" 2>/dev/null || true
	printf '[{"tag_name":"v9.9.8","draft":false,"prerelease":false}]\n' > "${caseDir}/releases.json"
	STUB_DIR="${caseDir}" fInstall "${h}" || true
	fCheck "${kind}: an upgrade keeps a launcher that wraps it in sh -c" fPresent '^Exec=sh -c ".*/silkterm --x"$' "${entry}"
	fCheck "${kind}: and installs the new program" fInstalled "${h}" 9.9.8
	sed -i 's|^Exec=.*|Exec=silkterm --x|' "${entry}" 2>/dev/null || true
	printf '[{"tag_name":"v9.9.9","draft":false,"prerelease":false}]\n' > "${caseDir}/releases.json"
	STUB_DIR="${caseDir}" fInstall "${h}" || true
	fCheck "${kind}: an upgrade keeps a launcher that names it bare" fPresent '^Exec=silkterm --x$' "${entry}"
	fCheck "${kind}: and installs the new program" fInstalled "${h}" 9.9.9
	sed -i 's|^Exec=.*|Exec=silkterm-old --x|' "${entry}" 2>/dev/null || true
	STUB_DIR="${caseDir}" fInstall "${h}" || true
	fCheck "${kind}: a launcher naming silkterm-old is rewritten" fPresent "^Exec=\"${h}/.local/bin/silkterm\"\$" "${entry}"

	## An upgrade over a running copy. A copy over it fails on Linux.
	caseDir="${work}/${kind}-rel-busy"
	fReleaseElf "${caseDir}" 9.9.8 9.9.9
	printf '[{"tag_name":"v9.9.8","draft":false,"prerelease":false}]\n' > "${caseDir}/releases.json"
	h="${work}/${kind}-busy"
	STUB_DIR="${caseDir}" fInstall "${h}" || true
	"${h}/.local/bin/silkterm" 30 &
	pid=$!
	printf '[{"tag_name":"v9.9.9","draft":false,"prerelease":false}]\n' > "${caseDir}/releases.json"
	rc=0; STUB_DIR="${caseDir}" fInstall "${h}" || rc=$?
	kill "${pid}" 2>/dev/null || true
	wait "${pid}" 2>/dev/null || true
	fCheck "${kind}: an upgrade goes over a running copy" test "${rc}" -eq 0
	fCheck "${kind}: and installs the new one" fInstalled "${h}" 9.9.9
	fCheck "${kind}: leaving nothing staged behind" test -z "$(find "${h}/.local/bin" -name '.silkterm*' 2>/dev/null)"
}
fCases bash
## install.bash targets the bash 3.2 macOS still has, and the host's bash 5
## takes things 3.2 doesn't, such as namerefs and ${x,,}. Never pulled here,
## since a test doesn't reach the network.
bash32Image="bash:3.2"
if command -v docker >/dev/null 2>&1 && docker image inspect "${bash32Image}" >/dev/null 2>&1; then
	fCases bash32
else
	echo "  skip install.bash under bash 3.2 (no docker, or no ${bash32Image} image)"
fi
if command -v pwsh >/dev/null 2>&1; then
	fCases ps1
	## Each run's download folder goes through its guard, failed runs' too.
	fCheck "ps1: no run leaves its download folder" test -z "$(find "${work}" -path '*/.tmp/silkterm-install-*' -prune -print)"
else
	echo "  skip install.ps1 cases (no pwsh)"
fi

## A BSD is told the release has no build for it. The ps1 used to take any OS
## that wasn't Windows or macOS for Linux, and install the Linux binary.
for kind in bash ps1; do
	if [[ "${kind}" = "ps1" ]] && ! command -v pwsh >/dev/null 2>&1; then echo "  skip ps1 on FreeBSD (no pwsh)"; continue; fi
	h="${work}/${kind}-freebsd"
	rc=0; INSTALLER="${kind}" fInstall "${h}" STUB_UNAME_S=FreeBSD || rc=$?
	fCheck "${kind}: FreeBSD fails" test "${rc}" -ne 0
	fCheck "${kind}: and says the release has no build for it" fSaid "${h}" "has no build for freebsd-"
	fCheck "${kind}: and installs nothing" test ! -e "${h}/.local/bin/silkterm"
done

## An option with no value says which one, rather than exiting in silence.
for opt in --release --target; do
	h="${work}/bash-bare${opt}"
	rc=0; INSTALL_ARGS="${opt}" fInstall "${h}" || rc=$?
	fCheck "bash: ${opt} with no value fails" test "${rc}" -ne 0
	fCheck "bash: and names the option" fSaid "${h}" "${opt} needs a value"
done

## install.bash read from stdin, as with curl | bash, and no terminal. $1 is the
## home, $2 bash or bash32, and the rest go to bash, such as -s -- --yes. setsid
## takes the terminal away, and docker gives none without -t.
fStdin() {
	local home="${1}" kind="${2}"; shift 2
	local -a run=(setsid -w bash)
	if [[ "${kind}" = "bash32" ]]; then
		run=(docker run --rm -i --network none --memory 512m --memory-swap 512m --oom-score-adj 1000
			--label silkterm-test=install -u "$(id -u):$(id -g)" -v "${work}:${work}"
			-e HOME="${home}" -e TMPDIR="${home}/.tmp" -e PATH="${stubDir}:/usr/local/bin:/usr/bin:/bin"
			-e STUB_DIR="${relDir}" -e STUB_API_CODE=200 -e STUB_LOG="${home}/.tmp/calls.log" "${bash32Image}" bash)
	fi
	mkdir -p "${home}/.tmp"
	env -i PATH="${stubDir}:/usr/bin:/bin" HOME="${home}" TMPDIR="${home}/.tmp" STUB_DIR="${relDir}" STUB_API_CODE=200 \
		STUB_LOG="${home}/.tmp/calls.log" "${run[@]}" "${@}" <"${root}/install.bash" >"${home}/out.log" 2>&1
}
## Without --yes the question used to read its answer from the script's next
## line, say it was canceled, and exit 0.
stdinKinds=(bash)
if command -v docker >/dev/null 2>&1 && docker image inspect "${bash32Image}" >/dev/null 2>&1; then stdinKinds+=(bash32); fi
for kind in "${stdinKinds[@]}"; do
	h="${work}/${kind}-stdin"
	rc=0; fStdin "${h}" "${kind}" || rc=$?
	fCheck "${kind}: the script on stdin with no terminal fails" test "${rc}" -ne 0
	fCheck "${kind}: and asks for --yes" fSaid "${h}" "Re-run with --yes"
	fCheck "${kind}: and installs nothing" test ! -e "${h}/.local/bin/silkterm"
	h="${work}/${kind}-stdin-yes"
	fStdin "${h}" "${kind}" -s -- --yes || true
	fCheck "${kind}: the script on stdin with --yes installs" fInstalled "${h}" 9.9.9
done

## With no curl, GNU wget installs, and one that can't keep a download on https,
## such as BusyBox's, is refused by name before anything is fetched. The host's
## own tools are linked into a folder without either, and the stand-in answers
## an option it doesn't know as BusyBox does.
noCurl="${work}/nocurl"
mkdir -p "${noCurl}/tools" "${noCurl}/gnu" "${noCurl}/busybox" "${noCurl}/none"
find /usr/bin /bin/ -maxdepth 1 ! -type d ! -name 'curl' ! -name 'wget' -exec ln -sf -t "${noCurl}/tools" {} +
cat > "${noCurl}/gnu/wget" <<'STUB'
#!/usr/bin/env bash
out=""; url=""
echo "wget ${*}" >>"${STUB_LOG}"
while [[ "$#" -gt 0 ]]; do
	case "$1" in
		--help) echo "  --content-on-error  --https-only  --show-progress"; exit 0 ;;
		-O|-qO) out="$2"; shift 2 ;;
		https://*) url="$1"; shift ;;
		*) shift ;;
	esac
done
case "${url}" in */releases\?*) cat "${STUB_DIR}/releases.json" ;; *) cat "${STUB_DIR}/${url##*/}" ;; esac >"${out}"
STUB
cat > "${noCurl}/busybox/wget" <<'STUB'
#!/bin/sh
echo "wget $*" >>"${STUB_LOG}"
for a in "$@"; do case "${a}" in --help) break ;; --*) echo "wget: unrecognized option: ${a#--}" >&2; break ;; esac; done
printf 'BusyBox v1.37.0 multi-call binary.\n\nUsage: wget [-cqS] [--spider] [-O FILE] URL...\n' >&2
case "${1:-}" in --help) exit 0 ;; esac
exit 1
STUB
chmod +x "${noCurl}/gnu/wget" "${noCurl}/busybox/wget"
cp "${stubDir}/uname" "${noCurl}/none/"
h="${work}/bash-gnu-wget"
STUB_BIN="${noCurl}/gnu" BASE_PATH="${noCurl}/tools" fInstall "${h}" || true
fCheck "bash: with GNU wget and no curl it installs" fInstalled "${h}" 9.9.9
fCheck "bash: and every fetch was held to https" test -z "$(grep -v -e '--https-only' -e '--help' "${h}/.tmp/calls.log")"
h="${work}/bash-busybox-wget"
rc=0; STUB_BIN="${noCurl}/busybox" BASE_PATH="${noCurl}/tools" fInstall "${h}" || rc=$?
fCheck "bash: with only BusyBox wget it fails" test "${rc}" -ne 0
fCheck "bash: and says it needs curl or GNU wget" fSaid "${h}" "Install curl or GNU wget"
fCheck "bash: without BusyBox's usage text or a word about the network" test -z "$(grep -iE 'usage:|unrecognized|network' "${h}/out.log")"
fCheck "bash: and it fetched nothing" fAbsent 'https://' "${h}/.tmp/calls.log"
fCheck "bash: with one blank line on each side" fSpaced "${h}"
h="${work}/bash-no-fetcher"
rc=0; STUB_BIN="${noCurl}/none" BASE_PATH="${noCurl}/tools" fInstall "${h}" || rc=$?
fCheck "bash: with neither it still says neither is installed" fSaid "${h}" "neither curl nor wget is installed"
## The image is Alpine's, so this one is BusyBox's own wget.
if [[ " ${stdinKinds[*]} " == *" bash32 "* ]]; then
	h="${work}/bash32-busybox-wget"
	rc=0; INSTALLER=bash32 STUB_BIN="${noCurl}/none" fInstall "${h}" || rc=$?
	fCheck "bash32: BusyBox's real wget is refused" test "${rc}" -ne 0
	fCheck "bash32: and the message says what to install" fSaid "${h}" "Install curl or GNU wget"
fi

## A relative TMPDIR, read from the folder the installer runs in. Its temp
## folder still goes at the end.
h="${work}/bash-relative-tmp"
mkdir -p "${h}/reltmp"
( cd "${h}" && env -i PATH="${stubDir}:/usr/bin:/bin" HOME="${h}" TMPDIR=reltmp STUB_DIR="${relDir}" STUB_API_CODE=200 \
	STUB_LOG="${h}/calls.log" bash "${root}/install.bash" --yes >"${h}/out.log" 2>&1 ) || true
fCheck "bash: a relative TMPDIR installs" fInstalled "${h}" 9.9.9
fCheck "bash: and leaves nothing in it" test -z "$(ls -A "${h}/reltmp")"

## install.ps1 without -Yes, where it can't ask. It used to say it was canceled
## and succeed. Read-Host throws under -NonInteractive, and with a terminal on stdin
## nothing else gives it away, so that case runs under a pty.
if command -v pwsh >/dev/null 2>&1; then
	fAsked(){
		fSaid "${1}" "Error: there's no terminal here to ask for confirmation" &&
			fSaid "${1}" "Re-run with -Yes" && [[ ! -e "${1}/.local/bin/silkterm" ]]
	}
	h="${work}/ps1-no-yes-devnull"
	rc=0; INSTALLER=ps1 fInstall "${h}" STUB_NO_YES=1 </dev/null || rc=$?
	fCheck "ps1: no -Yes and no input fails, asks for -Yes and installs nothing" test "${rc}" -ne 0 -a -n "$(fAsked "${h}" && echo y)"
	if command -v script >/dev/null 2>&1; then
		h="${work}/ps1-no-yes-pty"
		mkdir -p "${h}/.tmp"
		env -i PATH="${stubDir}:/usr/bin:/bin:${pwshDir}" HOME="${h}" TMPDIR="${h}/.tmp" STUB_DIR="${relDir}" \
			STUB_LOG="${h}/.tmp/calls.log" STUB_NO_YES=1 \
			script -qec "pwsh -NoProfile -NonInteractive -File '${meDir}/stubrun.ps1' -Installer '${root}/install.ps1'" /dev/null \
			</dev/null >"${h}/out.log" 2>&1 || true
		fCheck "ps1: no -Yes under -NonInteractive on a terminal asks for -Yes and installs nothing" fAsked "${h}"
		fCheck "ps1: and does not claim to have aborted" fNotSaid "${h}" "Canceled"
	else
		echo "  skip install.ps1 on a terminal (no script)"
	fi
fi

## install.ps1 writes the same entry, and its Exec goes through the same rule.
## Its own block is lifted out of the file, so the two can't drift apart.
if command -v pwsh >/dev/null 2>&1; then
	rc=0
	pwsh -NoProfile -File "${meDir}/desktop-entry.ps1" || rc=$?
	fCheck "install.ps1 writes a launcher that loads from a spaced path" test "${rc}" -eq 0
else
	echo "  skip install.ps1 launcher (no pwsh)"
fi

## The headless rig's run directory: predictable name, so it must refuse anything
## it doesn't own. Driven for real, in a sandbox of its own.
headless="${root}/cicd/utility/gui-headless.bash"
sandboxUser="silktest-$$-${RANDOM}"
runDir="/tmp/cicd-gui-headless-${sandboxUser}"
elsewhere="$(mktemp -d)"
ln -s "${elsewhere}" "${runDir}"
rc=0
USER="${sandboxUser}" "${headless}" status >/dev/null 2>&1 || rc=$?
fCheck "a run directory that is a link is refused" test "${rc}" -ne 0
rm -f "${runDir}"; fTestDir_Rm "${elsewhere}"

## And an ordinary one of our own is fine, with the mode it should have.
mkdir -p "${runDir}"
rc=0
USER="${sandboxUser}" "${headless}" status >/dev/null 2>&1 || rc=$?
fCheck "one of our own is used" test "${rc}" -eq 0
fCheck "and is not readable by anyone else" test "$(stat -c %a "${runDir}")" = "700"
fSafeRm "${runDir}"

## The rig's display: a number it didn't start, a pid file whose pid is now
## something else, and a second run's stop. Each on a free number, with the
## sandbox's own run directory.
fFreeDisplay(){ local n; for n in $(seq "${1}" 299); do [[ -e "/tmp/.X${n}-lock" || -e "/tmp/.X11-unix/X${n}" ]] || { echo "${n}"; return 0; }; done; return 1; }
fGone(){ local _; for _ in {1..50}; do [[ -d "/proc/${1}" ]] || return 0; sleep 0.1; done; return 1; }
if command -v Xvfb >/dev/null && command -v xdpyinfo >/dev/null; then
	mkdir -p "${runDir}"; chmod 700 "${runDir}"
	fRig(){ USER="${sandboxUser}" CICD_HEADLESS_DISPLAY=":${1}" CICD_HEADLESS_SIZE=320x200x24 "${headless}" "${@:2}"; }

	## Taken: someone else's server already has the number.
	n="$(fFreeDisplay 250)"
	Xvfb ":${n}" -screen 0 640x480x24 -nolisten tcp >/dev/null 2>&1 &
	foreign=$!
	for _ in {1..50}; do [[ -e "/tmp/.X${n}-lock" ]] && break; sleep 0.1; done
	rc=0; out="$(fRig "${n}" start 2>&1)" || rc=$?
	fCheck "a number another server holds is refused" test "${rc}" -ne 0
	fCheck "and not reported as started" bash -c '[[ "$1" != *Started* ]]' _ "${out}"
	fCheck "and the other server is left alone" test -d "/proc/${foreign}"
	kill "${foreign}" 2>/dev/null || true; fGone "${foreign}" || true

	## Stale: the pid file names a process that isn't our server.
	n="$(fFreeDisplay 250)"
	sleep 60 &
	decoy=$!
	echo "${decoy}" >"${runDir}/xvfb-${n}.pid"
	fCheck "a stale pid file is not a running server" bash -c '[[ "$(USER="$1" CICD_HEADLESS_DISPLAY=":$2" "$3" status)" == no\ Xvfb* ]]' _ "${sandboxUser}" "${n}" "${headless}"
	fRig "${n}" stop >/dev/null 2>&1 || true
	fCheck "and stop leaves its process alone" test -d "/proc/${decoy}"
	kill "${decoy}" 2>/dev/null || true

	## A pair of runs: the one that started the server keeps it until it stops it.
	n="$(fFreeDisplay 250)"
	gate="$(mktemp -d)"
	bash -c 'USER="$1" CICD_HEADLESS_DISPLAY=":$2" "$3" start >/dev/null 2>&1; touch "$4/up"; while [[ ! -e "$4/go" ]]; do sleep 0.1; done; USER="$1" CICD_HEADLESS_DISPLAY=":$2" "$3" stop >/dev/null 2>&1' \
		_ "${sandboxUser}" "${n}" "${headless}" "${gate}" &
	firstRun=$!
	for _ in {1..100}; do [[ -e "${gate}/up" ]] && break; sleep 0.1; done
	server="$(tr -dc '0-9' <"/tmp/.X${n}-lock" 2>/dev/null || true)"
	fCheck "the first run's server is up" test -n "${server}"
	rc=0; fRig "${n}" start >/dev/null 2>&1 || rc=$?
	fCheck "a second run's start is refused rather than shared" test "${rc}" -ne 0
	rc=0; fRig "${n}" stop >/dev/null 2>&1 || rc=$?
	fCheck "a second run's stop is refused" test "${rc}" -ne 0
	fCheck "and the first run's server is still up" test -d "/proc/${server:-0}"
	touch "${gate}/go"; wait "${firstRun}" || true
	fCheck "the first run's own stop ends it" fGone "${server:-0}"
	rm -f "${gate}/up" "${gate}/go"; rmdir "${gate}"

	## A run that ends without its stop, or is killed, takes its server with it. The `; true` keeps bash from exec'ing the rig, which would make this shell the owner.
	fWatchGone(){ local _; for _ in {1..60}; do [[ -d "/proc/${1}" ]] || return 0; sleep 0.1; done; return 1; }
	## The first run's short sleeps are long ones, so its watcher is still cleaning up when the killed run starts on the same number. The kill waits for that watcher to finish, since what it took from the new run is what's checked.
	slow="$(mktemp -d)"
	printf '#!/bin/sh\n[ "$1" = 0.1 ] && set -- 2\nexec "%s" "$@"\n' "$(command -v sleep)" >"${slow}/sleep"; chmod +x "${slow}/sleep"
	n="$(fFreeDisplay 250)"
	PATH="${slow}:${PATH}" bash -c 'USER="$1" CICD_HEADLESS_DISPLAY=":$2" CICD_HEADLESS_SIZE=320x200x24 "$3" start >/dev/null 2>&1; true' _ "${sandboxUser}" "${n}" "${headless}"
	server="$(tr -dc '0-9' <"/tmp/.X${n}-lock" 2>/dev/null || true)"
	fCheck "a run that ends without its stop had a server" test -n "${server}"
	fCheck "and the server goes with it" fWatchGone "${server:-0}"
	firstServer="${server:-0}"
	bash -c 'USER="$1" CICD_HEADLESS_DISPLAY=":$2" CICD_HEADLESS_SIZE=320x200x24 "$3" start >/dev/null 2>&1; sleep 60' _ "${sandboxUser}" "${n}" "${headless}" &
	killed=$!
	server=""; for _ in {1..100}; do server="$(tr -dc '0-9' 2>/dev/null <"/tmp/.X${n}-lock" || true)"; [[ -n "${server}" ]] && DISPLAY=":${n}" xdpyinfo >/dev/null 2>&1 && break; sleep 0.1; done
	for _ in {1..100}; do pgrep -f "gui-headless.* _watch .* ${firstServer} " >/dev/null || break; sleep 0.1; done
	kill -9 "${killed}" 2>/dev/null || true; wait "${killed}" 2>/dev/null || true
	fCheck "a killed run had a server" test -n "${server}"
	fCheck "and the server goes with it" fWatchGone "${server:-0}"
	fTestDir_Rm "${slow}"

	## A start killed while it asks a server that never answers. The xdpyinfo it leaves behind mustn't keep the number's lock, or every later start and stop waits on it.
	stuck="$(mktemp -d)"
	printf '#!/bin/sh\necho $$ >"%s/pid"\nexec sleep 60\n' "${stuck}" >"${stuck}/xdpyinfo"; chmod +x "${stuck}/xdpyinfo"
	n="$(fFreeDisplay 250)"
	PATH="${stuck}:${PATH}" bash -c 'USER="$1" CICD_HEADLESS_DISPLAY=":$2" CICD_HEADLESS_SIZE=320x200x24 "$3" start >/dev/null 2>&1 & echo "$!" >"$4/start"; wait' _ "${sandboxUser}" "${n}" "${headless}" "${stuck}" &
	killed=$!
	for _ in {1..100}; do [[ -s "${stuck}/pid" ]] && break; sleep 0.1; done
	server="$(tr -dc '0-9' 2>/dev/null <"/tmp/.X${n}-lock" || true)"
	fCheck "a start is waiting on its server" test -s "${stuck}/pid"
	kill -9 "$(<"${stuck}/start")" "${killed}" 2>/dev/null || true; wait "${killed}" 2>/dev/null || true
	rc=0; USER="${sandboxUser}" CICD_HEADLESS_DISPLAY=":${n}" timeout 15 "${headless}" stop >/dev/null 2>&1 || rc=$?
	fCheck "a stop isn't held up by what a killed start left running" test "${rc}" -eq 0
	fCheck "and the killed start's server is gone" fWatchGone "${server:-0}"
	[[ ! -s "${stuck}/pid" ]] || kill "$(<"${stuck}/pid")" 2>/dev/null || true
	fWatchGone "${server:-0}" || kill "${server}" 2>/dev/null || true
	rm -f "${stuck}/pid"

	## The same with the start still alive: a stop gives up and says who is in the way, and so does the start, once its server has had long enough.
	n="$(fFreeDisplay 250)"
	PATH="${stuck}:${PATH}" USER="${sandboxUser}" CICD_HEADLESS_DISPLAY=":${n}" CICD_HEADLESS_SIZE=320x200x24 "${headless}" start >/dev/null 2>&1 &
	starting=$!
	for _ in {1..100}; do [[ -s "${stuck}/pid" ]] && break; sleep 0.1; done
	server="$(tr -dc '0-9' 2>/dev/null <"/tmp/.X${n}-lock" || true)"
	rc=0; out="$(CICD_HEADLESS_LOCK_WAIT=1 fRig "${n}" stop 2>&1)" || rc=$?
	fCheck "a stop during a start gives up in the end" test "${rc}" -ne 0
	fCheck "and names the start it waited for" bash -c '[[ "$1" == *"(pid $2)"* ]]' _ "${out}" "${starting}"
	kill -9 "${starting}" 2>/dev/null || true
	rc=0; CICD_HEADLESS_LOCK_WAIT=1 fRig "${n}" stop >/dev/null 2>&1 || rc=$?
	fCheck "and goes ahead once that start is dead" test "${rc}" -eq 0
	fCheck "and its server is gone" fGone "${server:-0}"
	wait "${starting}" 2>/dev/null || true
	[[ ! -s "${stuck}/pid" ]] || kill "$(<"${stuck}/pid")" 2>/dev/null || true

	n="$(fFreeDisplay 250)"
	printf '#!/bin/sh\n[ "$1" = --foreground ] && { shift 2; set -- 1 "$@"; }\nexec "%s" "$@"\n' "$(command -v timeout)" >"${stuck}/timeout"; chmod +x "${stuck}/timeout"
	rc=0; PATH="${stuck}:${PATH}" CICD_HEADLESS_SIZE=320x200x24 USER="${sandboxUser}" CICD_HEADLESS_DISPLAY=":${n}" timeout 100 "${headless}" start >/dev/null 2>&1 || rc=$?
	fCheck "a start whose server never answers fails" test "${rc}" -eq 1
	fCheck "and leaves no server" test ! -e "/tmp/.X${n}-lock"
	fTestDir_Rm "${stuck}"

	n="$(fFreeDisplay 250)"
	bash -c 'USER="$1" CICD_HEADLESS_DISPLAY=":$2" CICD_HEADLESS_SIZE=320x200x24 "$3" start --keep >/dev/null 2>&1; true' _ "${sandboxUser}" "${n}" "${headless}"
	server="$(tr -dc '0-9' <"/tmp/.X${n}-lock" 2>/dev/null || true)"
	sleep 2
	fCheck "start --keep outlives its run" test -d "/proc/${server:-0}"
	fRig "${n}" stop >/dev/null 2>&1 || true
	fCheck "and a stop by hand ends it" fGone "${server:-0}"
	fSafeRm "${runDir}"
else
	echo "  skip the rig's display checks (no Xvfb or xdpyinfo)"
fi

if ((failures)); then echo "${failures} failed"; exit 1; fi
echo "all passed"

##	History:
##		- 20260908 JC: Created.
##		- 20260917 JC: The rig's display: taken, stale, and shared.
##		- 20260925 JC: Which release is picked, API failures, and a re-run that
##		               puts back a missing launcher.
##		- 20260926 JC: A release list as one object, an option with no value, and
##		               install.ps1 without -Yes where it can't ask.
##		- 20261028 JC: A download that fails its checksum installs nothing.
##		- 20261111 JC: install.bash cases under bash 3.2; blank-line layout and a
##		               bad target value.
##		- 20261118 JC: An upgrade keeps a launcher edited by hand.
##		- 20261120 JC: And one that wraps the program in sh -c or names it bare.
##		- 20261222: GNU wget and BusyBox wget, with no curl. The ps1's Windows swap.
##		- 20261222: The killed run starts while the last run's watcher is still cleaning up.
##		- 20261222: A stop after a start that was killed waiting on its server, or that is still waiting.
