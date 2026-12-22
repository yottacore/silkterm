#!/usr/bin/env bash

##	Purpose:
##		- The one way a script here removes a folder tree, per Safe removal in
##		  the CICD rules. Runs on macOS's bash 3.2 too. Source this. It defines functions and runs nothing.
##		- fSafeRm <path>: only somewhere under a folder named tmp, never that
##		  folder itself, or under this project's own folder in HOST_TEMP, since
##		  the macOS and Windows temp folders aren't named tmp. With HOST_TEMP
##		  set, never a whole folder right under it either, where other runs and
##		  sessions keep theirs.
##		- fSafeRm_Under <parent> <path>: only somewhere under the one parent
##		  named, for a folder outside a temp root, such as the target dir.
##		- Neither takes HOST_TEMP itself or this project's folder in it. Where
##		  HOST_TEMP is unset, that's TMPDIR or /tmp, as in Temp files.
##		- Both take one absolute path and refuse an empty one, "..", "//", a
##		  newline, a link, a path through a link, or one that isn't there. They
##		  stay on one filesystem, and say nothing when the removal went. A
##		  read-only folder inside is opened first, so it can't stop the removal.
##	History: At bottom of file.

##	Copyright © 2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]
##	Licensed under The MIT License (MIT). Full text at:
##		https://mit-license.org/
##	SPDX-License-Identifier: MIT

##	fSafeRm_Real <path>: where it really is, links followed, whether it's there or not, as realpath -m has it. In bash, since macOS's realpath has no -m and some callers' PATH has no realpath. Fails when it can't tell, or when a newline is in any name it reads. $( ) drops one at the end, so each read has an x after it.
fSafeRm_Real(){
	local -r nl=$'\n'
	local rest="${1:-}" at="" part="" link="" cwd="" hops=0
	[[ -n "${rest}" && "${rest}" != *"${nl}"* ]] || return 1
	## Git Bash hands HOST_TEMP over as Windows has it, C:\Users\me\tmp. Elsewhere that's a plain relative name. A share, //server/x, can't be walked from the root, so it's no answer.
	if [[ "${OSTYPE:-}" == msys* || "${OSTYPE:-}" == cygwin* ]]; then
		if [[ "${rest}" == [A-Za-z]:* || "${rest}" == *\\* ]]; then
			rest="$(cygpath -u -- "${rest}" 2>/dev/null && echo x)" || return 1
			rest="${rest%"${nl}x"}"
			[[ -n "${rest}" && "${rest}" != *"${nl}"* ]] || return 1
		fi
		[[ "${rest}" != //* ]] || return 1
	fi
	if [[ "${rest}" != /* ]]; then
		cwd="$(pwd -P && echo x)" || return 1
		cwd="${cwd%"${nl}x"}"
		[[ "${cwd}" == /* && "${cwd}" != *"${nl}"* ]] || return 1
		rest="${cwd}/${rest}"
	fi
	while [[ -n "${rest}" ]]; do
		part="${rest%%/*}"
		if [[ "${rest}" == */* ]]; then rest="${rest#*/}"; else rest=""; fi
		case "${part}" in
			""|.) continue ;;
			..) at="${at%/*}"; continue ;;
		esac
		if [[ ! -L "${at}/${part}" ]]; then at="${at}/${part}"; continue; fi
		hops=$((hops + 1)); [[ "${hops}" -le 40 ]] || return 1
		link="$(readlink "${at}/${part}" 2>/dev/null && echo x)" || return 1
		link="${link%"${nl}x"}"
		[[ -n "${link}" && "${link}" != *"${nl}"* ]] || return 1
		if [[ "${link}" == /* ]]; then at=""; fi
		rest="${link}/${rest}"
	done
	printf '%s\n' "${at:-/}"
}

##	Resolved once, since macOS's temp folder is behind the /var link. Empty when it can't be, and then every path is refused.
__safeRmHost="$(fSafeRm_Real "${HOST_TEMP:-${TMPDIR:-/tmp}}")" || __safeRmHost=""
__safeRmOwn="${__safeRmHost%/}/${EXE_NAME:-silkterm}"
##	Without HOST_TEMP the root is /tmp, and the short socket folders are right in it.
__safeRmHostSet="${HOST_TEMP:+1}"
##	Set by rundir.bash when the project's folder is another account's and this one gets its own. It's guarded the same.
__safeRmAlt=""

fSafeRm(){ fSafeRm_Do "" "${@}"; }

fSafeRm_Under(){
	local -r parent="${1:-}"
	if [[ -z "${parent}" || "${parent}" != /?* ]]; then printf 'safe-rm: refused, no parent: "%s"\n' "${parent}" >&2; return 1; fi
	shift
	fSafeRm_Do "${parent%/}" "${@}"
}

fSafeRm_Do(){
	local -r parent="${1}"
	shift
	local p="${1:-}" real=""
	if [[ "${#}" -ne 1 || -z "${p}" || "${p}" != /* || "${p}" == *..* || "${p}" == *//* || "${p}" == *$'\n'* ]]; then
		printf 'safe-rm: refused, bad path: "%s"\n' "${p}" >&2; return 1
	fi
	if [[ -z "${__safeRmHost}" ]]; then printf 'safe-rm: refused, no telling where the temp folder is: %s\n' "${p}" >&2; return 1; fi
	p="${p%/}"
	if [[ -n "${parent}" ]]; then
		if [[ "${p}" != "${parent}"/?* ]]; then printf 'safe-rm: refused, not under %s: %s\n' "${parent}" "${p}" >&2; return 1; fi
	elif ! [[ "${p}" =~ ^/(.+/)?tmp/[^/]+(/[^/]+)*$ || "${p}" == "${__safeRmOwn}"/?* || ( -n "${__safeRmAlt}" && "${p}" == "${__safeRmAlt}"/?* ) ]]; then
		printf 'safe-rm: refused, not under a tmp folder: %s\n' "${p}" >&2; return 1
	fi
	if [[ "${p}" == "${__safeRmHost}" || "${p}" == "${__safeRmOwn}" || "${p}" == "${__safeRmAlt}" || ( -z "${parent}" && -n "${__safeRmHostSet}" && "${p%/*}" == "${__safeRmHost%/}" ) ]]; then
		printf 'safe-rm: refused, a whole project temp folder: %s\n' "${p}" >&2; return 1
	fi
	if [[ -L "${p}" ]]; then printf 'safe-rm: refused, a link: %s\n' "${p}" >&2; return 1; fi
	real="$(fSafeRm_Real "${p}")" && [[ -e "${p}" ]] || { printf 'safe-rm: refused, not there: %s\n' "${p}" >&2; return 1; }
	if [[ "${real}" != "${p}" ]]; then printf 'safe-rm: refused, goes through a link: %s\n' "${p}" >&2; return 1; fi
	## The same by inode, since a disk that ignores case has more than one name for a folder.
	if [[ "${p}" -ef "${__safeRmHost}" || "${p}" -ef "${__safeRmOwn}" || "${p}" -ef "${__safeRmAlt}" || ( -z "${parent}" && -n "${__safeRmHostSet}" && "${p%/*}/" -ef "${__safeRmHost}" ) ]]; then
		printf 'safe-rm: refused, a whole project temp folder: %s\n' "${p}" >&2; return 1
	fi
	## A folder a test made read-only would stop rm partway, after it took the
	## run.pid the stale sweep goes by. Each one is opened before find reads it.
	find "${p}" -xdev -type d ! -perm -u=rwx -exec chmod u+rwx -- {} \; 2>/dev/null || true
	## macOS's rm has -x for it.
	if rm --one-file-system -f 2>/dev/null; then rm -rf --one-file-system -- "${p}"; else rm -rfx -- "${p}"; fi
}

##	History:
##		- 20261028 JC: Created.
##		- 20261031: HOST_TEMP itself and a whole project folder in it are refused.
##		- 20261106: A read-only folder inside is opened first, so the tree goes whole.
##		- 20261222: Works on macOS, with a resolver of its own and either rm.
##		- 20261222: A newline at the end of a link or the working folder is seen.
##		- 20261222: A drive path in HOST_TEMP is read as Git Bash reads it.
