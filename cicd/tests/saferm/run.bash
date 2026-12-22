#!/usr/bin/env bash
#  shellcheck disable=2016  ## 'expressions don't expand in single quotes.' The bash -c scripts take their own arguments.

##	- Purpose:
##		The guard every recursive removal in the pipeline goes through. A wrong
##		answer here deletes something that was never ours, so this plants
##		folders, links, and odd paths beside each other and checks only the ones
##		it may take go. The cases outside a tmp folder run under the target dir,
##		whose real path has none.
##	- Test ID: dehwp
##	- History: At bottom of file.

##	Copyright © 2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]
##	SPDX-License-Identifier: GPL-2.0-or-later

set -euo pipefail
meDir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=cicd/tests/_testdir.bash
source "${meDir}/../_testdir.bash"; fTestDir_Use
repoRoot="$(cd "${meDir}/../../.." && pwd)"
lib="${repoRoot}/cicd/utility/include/saferm.bash"
# shellcheck source=cicd/utility/include/saferm.bash
source "${lib}"

failures=0
fCheck(){ local -r what="${1}"; shift; if "${@}"; then echo "  ok   ${what}"; else echo "  FAIL ${what}"; failures=$((failures + 1)); fi; }
fRefused(){ ! "${@}" 2>/dev/null; }

work="$(cd -P "$(mktemp -d "${TMPDIR:-/tmp}/silk-saferm.XXXXXX")" && pwd -P)"
target="${CARGO_TARGET_DIR:-${repoRoot}/target}"
mkdir -p "${target}"
target="$(cd -P "${target}" && pwd -P)"
out=""
fEnd(){
	local -r rc=$?
	fSafeRm "${work}" || true
	[[ -z "${out}" ]] || fSafeRm_Under "${target}" "${out}" || true
	fTestDir_End "${rc}"
}
trap fEnd EXIT

## Under a tmp folder.
mkdir -p "${work}/a/b" "${work}/keep"; echo x >"${work}/a/b/f"; echo k >"${work}/keep/f"
said="$(fSafeRm "${work}/a" 2>&1)"
fCheck "a folder under a tmp folder goes" test ! -e "${work}/a"
fCheck "and nothing is printed" test -z "${said}"
fCheck "a trailing slash is the same folder" bash -c 'mkdir "$2/s" && source "$1" && fSafeRm "$2/s/" && [[ ! -e "$2/s" ]]' _ "${lib}" "${work}"
ln -s "${work}/keep" "${work}/lnk"
fCheck "a link is refused" fRefused fSafeRm "${work}/lnk"
fCheck "and it and what it points at stay" test -L "${work}/lnk" -a -f "${work}/keep/f"
fCheck "a path through a link is refused" fRefused fSafeRm "${work}/lnk/f"
fCheck "and what it reaches stays" test -f "${work}/keep/f"
mkdir -p "${work}/c"
fCheck "a path with .. is refused" fRefused fSafeRm "${work}/c/../keep"
fCheck "a path with // is refused" fRefused fSafeRm "${work}//keep"
fCheck "a path with a newline is refused" fRefused fSafeRm "${work}/keep"$'\n'
fCheck "an empty path is refused" fRefused fSafeRm ""
fCheck "no path is refused" fRefused fSafeRm
fCheck "a relative path is refused" fRefused fSafeRm "tmp/x"
fCheck "a path ending in /. is refused" fRefused fSafeRm "${work}/keep/."
fCheck "two paths are refused" fRefused fSafeRm "${work}/c" "${work}/keep"
fCheck "and neither goes" test -d "${work}/c" -a -f "${work}/keep/f"
fCheck "a path that isn't there is refused" fRefused fSafeRm "${work}/nope"
fCheck "the tmp folder itself is refused" fRefused fSafeRm /tmp
fCheck "so is the root" fRefused fSafeRm /

## Outside any tmp folder.
if [[ "/${target}/" == */tmp/* ]]; then
	echo "  skip the cases outside a tmp folder: the target dir is under one (${target})"
else
	out="$(mktemp -d "${target}/silk-saferm.XXXXXX")"
	mkdir -p "${out}/tmp/r1" "${out}/tmp/r2" "${out}/keep/sub" "${out}/keepnot/x" "${out}/ht/silkterm/r1" "${out}/ht/other/r1"
	echo k >"${out}/keep/f"
	fCheck "a folder outside a tmp folder is refused" fRefused fSafeRm "${out}/keep"
	fCheck "and stays" test -f "${out}/keep/f"
	fCheck "the tmp folder itself is refused" fRefused fSafeRm "${out}/tmp"
	fCheck "a folder in it goes" fSafeRm "${out}/tmp/r1"
	fCheck "and only that one" test ! -e "${out}/tmp/r1" -a -d "${out}/tmp/r2"
	ln -s "${out}/keep" "${out}/tmp/via"
	fCheck "a tmp path through a link to outside is refused" fRefused fSafeRm "${out}/tmp/via/sub"
	fCheck "and what it reaches stays" test -d "${out}/keep/sub"
	## HOST_TEMP's project folder counts too, as on macOS and Windows.
	fCheck "under HOST_TEMP's project folder goes" bash -c 'HOST_TEMP="$2/ht" source "$1" && fSafeRm "$2/ht/silkterm/r1" && [[ ! -e "$2/ht/silkterm/r1" ]]' _ "${lib}" "${out}"
	fCheck "that folder itself is refused" fRefused bash -c 'HOST_TEMP="$2/ht" source "$1" && fSafeRm "$2/ht/silkterm"' _ "${lib}" "${out}"
	fCheck "another project's is refused" fRefused bash -c 'HOST_TEMP="$2/ht" source "$1" && fSafeRm "$2/ht/other/r1"' _ "${lib}" "${out}"
	fCheck "and both stay" test -d "${out}/ht/silkterm" -a -d "${out}/ht/other/r1"
	## Under one named parent.
	fCheck "under the named parent goes" fSafeRm_Under "${out}/keep" "${out}/keep/sub"
	fCheck "and only that" test ! -e "${out}/keep/sub" -a -f "${out}/keep/f"
	fCheck "the parent itself is refused" fRefused fSafeRm_Under "${out}/keep" "${out}/keep"
	fCheck "a name that only starts like it is refused" fRefused fSafeRm_Under "${out}/keep" "${out}/keepnot/x"
	fCheck "another folder is refused" fRefused fSafeRm_Under "${out}/keep" "${out}/tmp/r2"
	fCheck "no parent is refused" fRefused fSafeRm_Under "" "${out}/keep"
	fCheck "a relative parent is refused" fRefused fSafeRm_Under "keep" "${out}/keep"
	fCheck "and all of them stay" test -f "${out}/keep/f" -a -d "${out}/keepnot/x" -a -d "${out}/tmp/r2"
fi

## HOST_TEMP itself and a whole project folder in it, here under a tmp folder,
## where the tmp rule alone would take them. Real folders, since a path that
## isn't there gets refused anyway.
ht="${work}/tmp/ht"
mkdir -p "${ht}/silkterm/r1" "${ht}/other/r1" "${ht}/loose" "${ht}/sock"
ln -s "${ht}" "${work}/tmp/htl"
fHt(){ HOST_TEMP="${ht}" bash -c 'source "$1"; shift; "$@"' _ "${lib}" "${@}"; }
fHtLink(){ HOST_TEMP="${work}/tmp/htl/" bash -c 'source "$1"; shift; "$@"' _ "${lib}" "${@}"; }
fNoHt(){ env -u HOST_TEMP TMPDIR="${ht}" bash -c 'source "$1"; shift; "$@"' _ "${lib}" "${@}"; }
fCheck "HOST_TEMP itself is refused" fRefused fHt fSafeRm "${ht}"
fCheck "so is this project's folder in it" fRefused fHt fSafeRm "${ht}/silkterm"
fCheck "and another project's" fRefused fHt fSafeRm "${ht}/other"
fCheck "with a trailing slash too" fRefused fHt fSafeRm "${ht}/other/"
fCheck "and it says why" grep -qF "refused, a whole project temp folder: ${ht}/other" <<<"$(fHt fSafeRm "${ht}/other" 2>&1)"
fCheck "a HOST_TEMP behind a link is resolved first" fRefused fHtLink fSafeRm "${ht}/other"
fCheck "and all of them stay" test -d "${ht}/silkterm/r1" -a -d "${ht}/other/r1"
fCheck "a run folder in another project's folder goes" fHt fSafeRm "${ht}/other/r1"
fCheck "and one in this project's" fHt fSafeRm "${ht}/silkterm/r1"
fCheck "and only those" test ! -e "${ht}/other/r1" -a ! -e "${ht}/silkterm/r1" -a -d "${ht}/other" -a -d "${ht}/silkterm"
fCheck "the one-parent form won't take HOST_TEMP" fRefused fHt fSafeRm_Under "${work}/tmp" "${ht}"
fCheck "or this project's folder" fRefused fHt fSafeRm_Under "${ht}" "${ht}/silkterm"
fCheck "but takes a folder made right in it, as the test run folders are" fHt fSafeRm_Under "${ht}" "${ht}/loose"
fCheck "with no HOST_TEMP, TMPDIR stands in" fRefused fNoHt fSafeRm "${ht}"
fCheck "and this project's folder in it is refused" fRefused fNoHt fSafeRm "${ht}/silkterm"
fCheck "while a folder right in it goes, as the socket folders in /tmp do" fNoHt fSafeRm "${ht}/sock"
fCheck "and HOST_TEMP's folders are still there" test -d "${ht}/silkterm" -a -d "${ht}/other" -a ! -e "${ht}/loose" -a ! -e "${ht}/sock"

## A HOST_TEMP written some other way is still the same folder: with // in front,
## or made only after the guard loads, with a slash at the end or behind a link.
fHtAs(){ HOST_TEMP="${1}" bash -c 'source "$1"; mkdir -p "$2/silkterm/r1" "$2/other/r1"; fSafeRm "$3"' _ "${lib}" "${2}" "${3}"; }
mkdir -p "${work}/tmp/real" "${work}/tmp/hs"; ln -s "${work}/tmp/real" "${work}/tmp/hl"
n=0
for sub in /other /silkterm ""; do
	n=$((n + 1)); mkdir -p "${work}/tmp/hs/dbl${n}"
	fCheck "HOST_TEMP${sub} is refused with // in front" fRefused fHtAs "/${work}/tmp/hs/dbl${n}" "${work}/tmp/hs/dbl${n}" "${work}/tmp/hs/dbl${n}${sub}"
	fCheck "HOST_TEMP${sub} is refused when it's made later, given with a slash" fRefused fHtAs "${work}/tmp/hs/late${n}/" "${work}/tmp/hs/late${n}" "${work}/tmp/hs/late${n}${sub}"
	fCheck "HOST_TEMP${sub} is refused when it's made later, behind a link" fRefused fHtAs "${work}/tmp/hl/${n}" "${work}/tmp/real/${n}" "${work}/tmp/real/${n}${sub}"
done

## Nor does a name on the way to it that ends in a newline hide it. A link to one, then a relative HOST_TEMP from a folder with one.
nl="${work}/tmp/nl"; mkdir -p "${nl}/real/silkterm/r1" "${nl}/real/other/r1" "${nl}/cwd"$'\n'; ln -s real "${nl}/up"$'\n'; ln -s "up"$'\n' "${nl}/ht"; ln -s ../real "${nl}/cwd"$'\n'"/ht"
fHtNl(){ (cd "${1}" && HOST_TEMP="${2}" bash -c 'source "$1"; shift; "$@"' _ "${lib}" "${@:3}"); }
for sub in /other /silkterm ""; do
	mkdir -p "${nl}/real/silkterm/r1" "${nl}/real/other/r1"
	fCheck "HOST_TEMP${sub} is refused behind a link to a name that ends in a newline" fRefused fHtNl / "${nl}/ht" fSafeRm "${nl}/real${sub}"
	mkdir -p "${nl}/real/silkterm/r1" "${nl}/real/other/r1"
	fCheck "HOST_TEMP${sub} is refused when it's relative to a folder with one" fRefused fHtNl "${nl}/cwd"$'\n' ht fSafeRm "${nl}/real${sub}"
done
mkdir -p "${nl}/real"
fCheck "and in the one-parent form" fRefused fHtNl / "${nl}/ht" fSafeRm_Under "${nl}" "${nl}/real"

## The callers that resolve a folder first don't take the one beside it either.
sw="${work}/tmp/sw"; mkdir -p "${sw}/d"$'\n'"/r" "${sw}/d/r" "${sw}/e"$'\n'"/r" "${sw}/e/r"
bash -c 'source "$1"; fSweep_Remove "$2" "run folders"; fSweep_Remove "$3" "run folders" "${3%/*}"' _ "${lib%/*}/sweep.bash" "${sw}/d"$'\n'"/r" "${sw}/e"$'\n'"/r" 2>/dev/null || true
fCheck "the sweep of a folder in one with a newline at the end leaves the one without" test -d "${sw}/d/r" -a -d "${sw}/e/r"
SILKTERM_TEST_DIR="${sw}/d"$'\n' bash -c 'source "$1"; fTestDir_Rm "${SILKTERM_TEST_DIR}/r"' _ "${repoRoot}/cicd/tests/_testdir.bash" 2>/dev/null || true
fCheck "and so does a test's own removal" test -d "${sw}/d/r"
mkdir -p "${sw}/o" "${sw}/o"$'\n'; ln -s "o"$'\n' "${sw}/silkterm"
said="$(env -u SILKTERM_TEST_DIR HOST_TEMP="${sw}" bash -c 'source "$1"; fTestDir_Make && mkdir "$2/${SILKTERM_TEST_DIR##*/}"' _ "${repoRoot}/cicd/tests/_testdir.bash" "${sw}/o" 2>&1)" || true
fCheck "and the end of a test run, with one of the same name in each" test -n "$(ls -A "${sw}/o")"
fCheck "which says why it left its own" grep -qE '^test run folder: could not remove .*: no telling where' <<<"${said}"

## A HOST_TEMP that can't be resolved could be any folder, so nothing goes. One known by another name, as on a disk that ignores case, is told by its inode.
mkdir -p "${work}/tmp/spare/x"; ln -s ring "${work}/tmp/ring"; ln -s "${work}/tmp/under/more" "${work}/tmp/under"
for bad in ring under; do
	said="$(HOST_TEMP="${work}/tmp/${bad}" bash -c 'source "$1"; fSafeRm "$2" || fSafeRm_Under "${2%/*}" "$2"' _ "${lib}" "${work}/tmp/spare/x" 2>&1)" || true
	fCheck "with HOST_TEMP a link that goes nowhere (${bad}), both forms refuse everything" test -d "${work}/tmp/spare/x" -a "$(grep -c 'refused, no telling' <<<"${said}")" -eq 2
done
fAlias(){ HOST_TEMP="${ht}" bash -c 'source "$1"; __safeRmHost+="/."; __safeRmOwn="${__safeRmHost}/silkterm"; shift; "$@"' _ "${lib}" "${@}"; }
mkdir -p "${ht}/other/r2"
for sub in "" /other /silkterm; do fCheck "HOST_TEMP${sub} is refused under another name for it" fRefused fAlias fSafeRm "${ht}${sub}"; done
fCheck "and in the one-parent form" fRefused fAlias fSafeRm_Under "${work}/tmp" "${ht}"
fCheck "while a run folder in it goes" fAlias fSafeRm "${ht}/other/r2"

## macOS's realpath takes no -e or -m, and its rm has -x in place of
## --one-file-system. Stand-ins that refuse the same options.
mac="${work}/mac"; mkdir -p "${mac}/bin" "${mac}/tmp/a/ro/b" "${mac}/tmp/keep"
chmod 555 "${mac}/tmp/a/ro"; ln -s "${mac}/tmp/keep" "${mac}/tmp/lnk"
printf '#!/bin/sh\ncase "$1" in -[!q]*) echo "realpath: illegal option" >&2; exit 1 ;; esac\nexec /usr/bin/realpath "$@"\n' >"${mac}/bin/realpath"
printf '#!/bin/sh\ncase "$1" in --*) echo "rm: illegal option" >&2; exit 64 ;; -*x*) shift; exec /usr/bin/rm -r -f --one-file-system "$@" ;; esac\nexec /usr/bin/rm "$@"\n' >"${mac}/bin/rm"
chmod +x "${mac}/bin/realpath" "${mac}/bin/rm"
fMac(){ PATH="${mac}/bin:${PATH}" bash -c 'source "$1"; shift; "$@"' _ "${lib}" "${@}"; }
fCheck "a folder goes with macOS's realpath and rm" fMac fSafeRm "${mac}/tmp/a"
fCheck "and it's gone" test ! -e "${mac}/tmp/a"
fCheck "and a link is still refused there" fRefused fMac fSafeRm "${mac}/tmp/lnk"
fCheck "and a path through one" fRefused fMac fSafeRm "${mac}/tmp/lnk/x"

## A run's own folder, from rundir.bash, which the hooks and ci-mac.bash use.
fRunTemp(){ HOST_TEMP="${1}" bash -c 'source "$1/cicd/utility/include/rundir.bash"; d=""; fRunDir_Temp d && echo "$(cat "$d/run.pid") $$ $d" && fSafeRm "$d" && [[ ! -e "$d" ]]' _ "${repoRoot}"; }
mkdir -p "${work}/tmp/rt"; ln -s "${work}/tmp/rt" "${work}/tmp/rtl"
said="$(fRunTemp "${work}/tmp/rtl")" || said="failed"
fCheck "a run folder is made in HOST_TEMP's silkterm folder, link resolved, and goes" bash -c 'read -r a b d <<<"$1"; [[ "$a" == "$b" && "$d" =~ ^"$2"/silkterm/[0-9]{8}-[0-9]{6}_001$ ]]' _ "${said}" "${work}/tmp/rt"
said="$(fRunTemp "${work}/tmp/rtl/new" 2>/dev/null)" || said="failed"
fCheck "and so does one in a HOST_TEMP behind a link that isn't there yet" test "${said}" != "failed" -a -z "$(ls -A "${work}/tmp/rt/new/silkterm")"

## Git Bash gets HOST_TEMP as Windows has it. A stand-in cygpath maps drive W to a folder here, and OSTYPE says msys. Run from a folder that has to stay empty, as the clone would.
win="${work}/win"; mkdir -p "${win}/bin" "${win}/clone" "${win}/w/tmp/me" "${win}/w/ht"
# shellcheck disable=1003  ## the backslashes are the stand-in's own
printf '%s\n' '#!/usr/bin/env bash' '[[ "$1" == -u && "$2" == -- ]] || exit 1' 'p="${3//\\//}"' 'case "${p}" in [Ww]:*) p="${WIN_W}${p:2}" ;; [A-Za-z]:*) exit 1 ;; esac' 'printf "%s\n" "${p}"' >"${win}/bin/cygpath"
chmod +x "${win}/bin/cygpath"
# Git Bash's mkdir makes the folder with -m 700, then says it can't set that and fails
printf '%s\n' '#!/usr/bin/env bash' 'PATH="${PATH#*:}" mkdir "$@" || exit' '[[ " $* " != *" -m "* ]] || { echo "mkdir: cannot change permissions" >&2; exit 1; }' >"${win}/bin/mkdir"
chmod +x "${win}/bin/mkdir"
fWin(){ (cd "${win}/clone" && WIN_W="${win}/w" OSTYPE="${1}" HOST_TEMP="${2}" PATH="${win}/bin:${PATH}" bash -c 'source "$1/cicd/utility/include/rundir.bash"; shift; "$@"' _ "${repoRoot}" "${@:3}"); }
fWinReal(){ [[ "$(fWin msys "${1}" fSafeRm_Real "${1}")" == "${2}" ]]; }
fWinRun(){ local said; said="$(fWin "${1}" "${2}" eval 'd=""; fRunDir_Temp d && echo "$d" && fSafeRm "$d" && [[ ! -e "$d" ]]')" && [[ "${said}" =~ ^"${3}"/silkterm/[0-9]{8}-[0-9]{6}_[0-9]{3}$ ]]; }
for form in 'W:\tmp\me' 'w:\tmp\me\' 'W:/tmp/me' 'W:\tmp/me'; do
	fCheck "in Git Bash, ${form} is the folder on that drive" fWinReal "${form}" "${win}/w/tmp/me"
	fCheck "and a run folder is made in it, and goes" fWinRun msys "${form}" "${win}/w/tmp/me"
done
fCheck "with only this account let in" test "$(fWin msys 'W:\tmp\me' eval 'd=""; fRunDir_Temp d && stat -c %a "$d" && fSafeRm "$d"')" == 700
fCheck "in Cygwin too, and outside a tmp folder" fWinRun cygwin 'W:\ht' "${win}/w/ht"
fCheck "a path that starts with a slash is as it was" fWinReal "${win}/w/ht" "${win}/w/ht"
fCheck "HOST_TEMP given that way is still refused itself" fRefused fWin msys 'W:\tmp\me' fSafeRm "${win}/w/tmp/me"
fCheck "and so is this project's folder in it" fRefused fWin msys 'W:\tmp\me' fSafeRm "${win}/w/tmp/me/silkterm"
fCheck "and both stay" test -d "${win}/w/tmp/me/silkterm"
for form in 'Q:\gone' '\\server\share' '//server/share'; do fCheck "${form}, which can't be told, gets no run folder" bash -c '[[ "$1" == *"no telling where the temp folder is"* && "$1" != *made ]]' _ "$(fWin msys "${form}" eval 'd=""; fRunDir_Temp d && echo made' 2>&1 || true)"; done
fCheck "and nothing is made in the folder it ran from" test -z "$(ls -A "${win}/clone")"
fCheck "on Linux it's a plain name, as realpath has it" test "$(fWin linux-gnu 'W:\tmp' fSafeRm_Real 'W:\tmp')" == "${win}/clone/W:\tmp"

## Another account's silkterm folder in a shared temp folder. A link or a read-only one stands in for it, except to root, who can write anywhere.
mkdir -p "${work}/tmp/sh1" "${work}/tmp/sh2/silkterm" "${work}/tmp/sh3" "${work}/tmp/sh3/silkterm-${EUID}" "${work}/tmp/elsewhere"
ln -s "${work}/tmp/elsewhere" "${work}/tmp/sh1/silkterm"; ln -s "${work}/tmp/elsewhere" "${work}/tmp/sh3/silkterm"; chmod 555 "${work}/tmp/sh2/silkterm"
fShared(){ env -u HOST_TEMP TMPDIR="${1}" bash -c 'source "$1/cicd/utility/include/rundir.bash"; d=""; fRunDir_Temp d || exit 1; echo "$d"; ! fSafeRm "${d%/*}" 2>/dev/null && fSafeRm "$d" && [[ ! -e "$d" && -d "${d%/*}" ]]' _ "${repoRoot}"; }
fSharedOwn(){ local said; said="$(fShared "${work}/tmp/${1}")" && [[ "${said}" =~ ^"${work}/tmp/${1}/silkterm-${EUID}"/[0-9]{8}-[0-9]{6}_001$ ]]; }
fCheck "a silkterm folder that's a link gets a folder per account, which is guarded, and the run folder in it goes" fSharedOwn sh1
if ((EUID)); then fCheck "and so does one this account can't write in" fSharedOwn sh2; fi
rmdir "${work}/tmp/sh3/silkterm-${EUID}"; ln -s "${work}/tmp/elsewhere" "${work}/tmp/sh3/silkterm-${EUID}"
fCheck "with both taken it says so, and makes nothing" bash -c '[[ "$1" == *"couldn'"'"'t make a folder of this account"* && -z "$(ls -A "$2")" ]]' _ "$(fShared "${work}/tmp/sh3" 2>&1 || true)" "${work}/tmp/elsewhere"
fOurs(){ bash -c 'source "$1/cicd/utility/include/rundir.bash"; fRunDir_Ours "$2"' _ "${repoRoot}" "${1}"; }
fCheck "a folder of this account's is ours" fOurs "${work}/keep"
if [[ ! -O /tmp && -w /tmp ]]; then fCheck "and one of another's isn't, though it can be written in" fRefused fOurs /tmp; else echo "  skip a folder of another account's: /tmp is this one's"; fi
fCheck "HOST_TEMP's own folder is used when it's ours" bash -c '[[ "$1" == */tmp/sh2b/silkterm/* ]]' _ "$(mkdir "${work}/tmp/sh2b"; fShared "${work}/tmp/sh2b")"

## The release artifacts folder, cleared by cicd.bash's own lines, only under
## cicd/artifacts in the repo it was given.
clear="$(sed -n '/^\t\tif \[\[ -e "\${artDir}" || -L "\${artDir}" \]\]; then$/,/^\t\tfi$/p' "${repoRoot}/cicd/cicd.bash")"
fCheck "the clear is found in cicd.bash" test "$(grep -c 'fSafeRm_Under' <<<"${clear}")" -eq 1
# shellcheck disable=2034,2329  ## the lifted lines read them
fClear(){ (
	local root="${1}" RELEASE_ARTIFACT_DIR="${2}" artDir="${1}/${2}"
	fDie(){ echo "DIE: ${*}"; exit 1; }
	eval "${clear}"
) >/dev/null 2>&1; }
mkdir -p "${work}/repo/cicd/artifacts/release" "${work}/repo/art"
echo a >"${work}/repo/cicd/artifacts/release/f"; echo b >"${work}/repo/art/f"; echo c >"${work}/repo/cicd/artifacts/lint"
fCheck "the release folder is cleared" fClear "${work}/repo" cicd/artifacts/release
fCheck "and its neighbour stays" test ! -e "${work}/repo/cicd/artifacts/release" -a -f "${work}/repo/cicd/artifacts/lint"
fCheck "one outside cicd/artifacts stops the run" fRefused fClear "${work}/repo" art
fCheck "and stays" test -f "${work}/repo/art/f"
fCheck "so does cicd/artifacts itself" fRefused fClear "${work}/repo" cicd/artifacts
fCheck "and it stays" test -f "${work}/repo/cicd/artifacts/lint"

## Every recursive removal in a bash file goes through it: the pipeline, the
## tests, the utilities, and the git hooks. install.bash runs alone, so it has a
## guard of its own, checked below. A bash file is a .bash or .sh, or one
## whose first line names bash or sh. The tracked ones, as the lint takes them.
fBare(){
	grep -HnE "(^|[;&|{(\`'\"[:space:]])(command +|\\\\)?rm( +-[A-Za-z]+)* +(-[A-Za-z]*[rR]|--recursive)" "${@}" /dev/null \
		| grep -vE '^[^:]+:[0-9]+:[[:space:]]*#' || true
}
mapfile -t shFiles < <(cd "${repoRoot}" && git ls-files -z | xargs -0 awk -v root="${repoRoot}/" \
	'FNR == 1 { if (FILENAME ~ /\.(bash|sh)$/ || $0 ~ /^#!.*[\/ ](ba)?sh([ \t]|$)/) print root FILENAME; nextfile }')
fCheck "the bash files are found" test "${#shFiles[@]}" -gt 60
said="$(fBare "${shFiles[@]}" | grep -vF -e "${lib}:" -e "${repoRoot}/install.bash:" || true)"
fCheck "no bare recursive rm in any of them" test -z "${said}"
[[ -z "${said}" ]] || printf '    %s\n' "${said//$'\n'/$'\n'    }"
fCheck "and one in the guard" test "$(fBare "${lib}" | wc -l)" -eq 1
for f in utility/git-hooks/pre-commit utility/git-hooks/pre-push utility/include/termbench-run.bash utility/include/sizebench-run.bash cicd/ci-mac.bash; do
	fCheck "${f} is one of them" bash -c '[[ " ${*:2} " == *" $1 "* ]]' _ "${repoRoot}/${f}" "${shFiles[@]}"
	fCheck "and makes a run folder rather than one of its own" bash -c 'grep -q "fRunDir_Temp " "$1" && ! grep -q "mktemp -d" "$1"' _ "${repoRoot}/${f}"
done
## install.bash's own copy.
guard="$(sed -n '/^function fSafeRm_Under() {/,/^}/p' "${repoRoot}/install.bash")"
fCheck "install.bash has one, in its guard" test "$(fBare "${repoRoot}/install.bash" | wc -l)" -eq 1 -a "$(fBare <(echo "${guard}") | wc -l)" -eq 1
fInst(){ ( eval "${guard}"; fSafeRm_Under "${@}" ); }
mkdir -p "${work}/in/a/b" "${work}/in/keep" "${work}/innot"; ln -s "${work}/in/keep" "${work}/in/lnk"; mkdir "${work}/in/keep/sub"
fCheck "install.bash's takes a folder under the parent" fInst "${work}/in" "${work}/in/a"
fCheck "and only that" test ! -e "${work}/in/a" -a -d "${work}/in/keep/sub"
fCheck "but not the parent" fRefused fInst "${work}/in" "${work}/in"
fCheck "nor a name that only starts like it" fRefused fInst "${work}/in" "${work}/innot"
fCheck "nor a link" fRefused fInst "${work}/in" "${work}/in/lnk"
fCheck "nor a path through one" fRefused fInst "${work}/in" "${work}/in/lnk/sub"
fCheck "nor .., //, /., or nothing" bash -c 'eval "$1"; for p in "$2/in/x/../keep" "$2/in//keep" "$2/in/keep/." ""; do ! fSafeRm_Under "$2/in" "$p" 2>/dev/null || exit 1; done' _ "${guard}" "${work}"
fCheck "and all of them stay" test -d "${work}/in/keep/sub" -a -d "${work}/innot"
## Its 2 folders, made and removed by its own lines, with TMPDIR in other forms.
inTmp="$(sed -n '/^function fCleanup() {/,/^}/p; /^function fMakeTmp() {/,/^}/p' "${repoRoot}/install.bash")"
fInTmp(){ TMPDIR="${1}" bash -c 'set -u; exeName=silkterm; eval "$1"; tmpDir="$(fMakeTmp)" && authDir="$(fMakeTmp)" && [[ -d "$tmpDir" && -d "$authDir" && "$tmpDir" != "$authDir" ]] && fCleanup && [[ ! -e "$tmpDir" && ! -e "$authDir" ]]' _ "${guard}"$'\n'"${inTmp}"; }
mkdir -p "${work}/in/a..b" "${work}/in/..c" "${work}/in/d.."
for form in "${work}/in" "/${work}/in" "///${work}/in/" "${work}/in/a..b" "${work}/in/..c" "${work}/in/d../" "${work}/in/lnk" "${work}/in/keep/../a..b"; do
	fCheck "install.bash's folders both go, with TMPDIR as ${form/"${work}"/<work>}" fInTmp "${form}"
done
mkdir -p "${work}/in/nl" "${work}/in/nl"$'\n'
fCheck "install.bash makes none when TMPDIR ends in a newline" fRefused fInTmp "${work}/in/nl"$'\n'
fCheck "nor one in the folder without it" test -z "$(ls -A "${work}/in/nl")"
fCheck "and .. as a part of the path is still refused" bash -c 'eval "$1"; for p in "$2/in/keep/.." "$2/in/keep/../a..b" "$2/in/../innot"; do ! fSafeRm_Under "$2/in" "$p" 2>/dev/null || exit 1; done; [[ -d "$2/in/a..b" && -d "$2/innot" ]]' _ "${guard}" "${work}"
## Built from r, so this file's own lines don't match.
r="rm"
fCheck "the check finds the forms it looks for" test "$(fBare <(printf '%s\n' "${r} -rf a" "x; ${r} -f -r a" "trap '${r} -Rf a' EXIT" "\\${r} --recursive a" "command ${r} -fr a" "## ${r} -rf a" "docker run --${r} a" "${r} -f a") | wc -l)" -eq 5

## The same for every tracked Python file, by name or first line, and
## the Python copy of the guard and its own test.
fBarePy(){ grep -HnE '\brmtree\b' "${@}" /dev/null | grep -vE '^[^:]+:[0-9]+:[[:space:]]*#' || true; }
mapfile -t pyFiles < <(cd "${repoRoot}" && git ls-files -z | xargs -0 awk -v root="${repoRoot}/" \
	'FNR == 1 { if (FILENAME ~ /\.py$/ || $0 ~ /^#!.*[\/ ]python[0-9.]*([ \t]|$)/) print root FILENAME; nextfile }')
fCheck "the Python files are found" test "${#pyFiles[@]}" -gt 20
said="$(fBarePy "${pyFiles[@]}")"
fCheck "no bare rmtree in any of them" test -z "${said}"
[[ -z "${said}" ]] || printf '    %s\n' "${said//$'\n'/$'\n'    }"
r="rmtree"
fCheck "the Python check finds the forms it looks for" test "$(fBarePy <(printf '%s\n' "shutil.${r}(a)" "from shutil import ${r}" "	${r}(a, ignore_errors=True)" "## ${r}(a)" "	# ${r}(a)" "x.${r}s(a)") | wc -l)" -eq 3
fCheck "the Python guard's test (depj1) passes" python3 -I "${meDir}/run.py"

## A test's own folders, through fTestDir_Rm, under the run's test folder only.
mkdir -p "${work}/td/run/w1/sub" "${work}/td/other"; echo k >"${work}/td/other/f"
ln -s "${work}/td/run" "${work}/td/via"
fTdRm(){ ( SILKTERM_TEST_DIR="${work}/td/${1}"; fTestDir_Rm "${2}" ); }
fCheck "a folder in the test folder goes" fTdRm run "${work}/td/run/w1"
fCheck "and only that" test ! -e "${work}/td/run/w1" -a -d "${work}/td/run"
mkdir -p "${work}/td/run/w2"
fCheck "so does one named by a test folder behind a link" fTdRm via "${work}/td/via/w2"
fCheck "and it's gone" test ! -e "${work}/td/run/w2"
fCheck "a path that isn't there is left alone" fTdRm run "${work}/td/run/nope"
fCheck "the test folder itself is refused" fRefused fTdRm run "${work}/td/run"
fCheck "one outside it is refused" fRefused fTdRm run "${work}/td/other"
fCheck "and stays" test -f "${work}/td/other/f"
ln -s "${work}/td/other" "${work}/td/run/lnk"
fCheck "a link in it is refused" fRefused fTdRm run "${work}/td/run/lnk"
fCheck "and what it points at stays" test -f "${work}/td/other/f"
fCheck "with no test folder it's refused" fRefused bash -c 'unset SILKTERM_TEST_DIR; source "$1"; fTestDir_Rm "$2"' _ "${meDir}/../_testdir.bash" "${work}/td/other"
fCheck "and still stays" test -f "${work}/td/other/f"

## The PowerShell copy, which cicd-win.ps1 goes through, and its own test.
fBareWin(){ grep -HniE 'Remove-Item.*-Recurse' "${@}" | grep -vE '^[^:]+:[0-9]+:[[:space:]]*##' || true; }
fCheck "no bare Remove-Item -Recurse in cicd-win.ps1" test -z "$(fBareWin "${repoRoot}/cicd/cicd-win.ps1")"
## Nor in any other script: the test scripts, install.ps1, and the launcher the
## Windows scenarios get. A short name or a recursive .NET delete counts too.
## The tracked ones, as the PowerShell lint takes them.
mapfile -t psFiles < <(git -C "${repoRoot}" ls-files '*.ps1' | sed "s|^|${repoRoot}/|")
fCheck "the PowerShell scripts are found" test "${#psFiles[@]}" -gt 20
psFiles+=(/dev/null)
fBareAny(){
	grep -HniE '\b(remove-item|ri|rm|del|erase|rd|rmdir)\b[^#]*[[:space:]]-r(ecurse)?\b|\]::Delete\([^)]*,[[:space:]]*\$true' "${@}" \
		| grep -vE '^[^:]+:[0-9]+:[[:space:]]*##' || true
}
said="$(fBareWin "${psFiles[@]}" "${repoRoot}/cicd/tests/wingui/run.bash"; fBareAny "${psFiles[@]}")"
fCheck "or in the other PowerShell scripts" test -z "${said}"
[[ -z "${said}" ]] || printf '    %s\n' "${said//$'\n'/$'\n'    }"
if command -v pwsh >/dev/null 2>&1; then
	fCheck "the PowerShell guard's test (dehyk) passes" pwsh -NoProfile -NonInteractive -File "${meDir}/win.ps1"
else
	echo "  skip the PowerShell guard (no pwsh)"
fi

if ((failures)); then echo "${failures} failed"; exit 1; fi
echo "all passed"

##	History:
##		- 20261028 JC: Created.
##		- 20261028: The PowerShell copy, and cicd-win.ps1 through it.
##		- 20261031: Every PowerShell script, the test scripts, and install.ps1 too.
##		- 20261031: Every bash file in cicd/, and the tests' own fTestDir_Rm.
##		- 20261031: HOST_TEMP itself and a whole project folder in it.
##		- 20261031: The Python copy, and every Python file in cicd/ through it.
##		- 20261222: Every tracked bash and Python file. macOS's realpath and rm, run
##		            folders, and install.bash's own guard.
##		- 20261222: HOST_TEMP written with //, and one that isn't there yet.
##		- 20261222: Another account's silkterm folder, and install.bash's folders
##		            with TMPDIR in other forms.
##		- 20261222: HOST_TEMP behind a name that ends in a newline, and the sweep, the test folder, and install.bash with one.
##		- 20261222: HOST_TEMP as a drive path, as Git Bash gets it.
