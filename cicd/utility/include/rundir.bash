#!/usr/bin/env bash

##	Purpose:
##		- Makes a run's own temp folder, HOST_TEMP/silkterm/YYYYmmDD-HHMMSS_NNN,
##		  where the safe removal guard takes it, and a later pipeline run sweeps
##		  up one that was left. Apart from sweep.bash, since the git hooks and
##		  ci-mac.bash run on macOS's bash 3.2. Source this. It defines functions,
##		  saferm.bash's too, and runs nothing.
##	History: At bottom of file.

##	Copyright © 2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]
##	Licensed under The MIT License (MIT). Full text at:
##		https://mit-license.org/
##	SPDX-License-Identifier: MIT

#  shellcheck source=cicd/utility/include/saferm.bash
source "$(dirname "${BASH_SOURCE[0]}")/saferm.bash"

##	fRunDir_Ours <dir>: makes it if need be. True when it's a real folder of this account's that it can write in. In another account's, that account could swap a run folder for one of its own.
fRunDir_Ours(){
	mkdir -p -- "${1}" 2>/dev/null || true
	[[ -d "${1}" && ! -L "${1}" && -O "${1}" && -w "${1}" && -x "${1}" ]]
}

##	fRunDir_Base <var>: this project's own temp folder, made, or silkterm-<uid> beside it when another account has that one, since /tmp is shared.
fRunDir_Base(){
	local base_k4p="${__safeRmOwn}"
	if [[ -z "${__safeRmHost}" ]]; then echo "cleanup: no telling where the temp folder is: ${HOST_TEMP:-${TMPDIR:-/tmp}}" >&2; return 1; fi
	if ! fRunDir_Ours "${base_k4p}"; then
		base_k4p="${__safeRmOwn}-${EUID}"
		if ! fRunDir_Ours "${base_k4p}"; then echo "cleanup: couldn't make a folder of this account's, ${__safeRmOwn} or ${base_k4p}" >&2; return 1; fi
		__safeRmAlt="${base_k4p}"
	fi
	printf -v "${1}" '%s' "${base_k4p}"
}

##	fRunDir_Temp <dir var>: a run folder in this project's own temp folder.
##	Remove it with fSafeRm.
fRunDir_Temp(){
	local parent_t6w=""
	fRunDir_Base parent_t6w && fSweep_RunDir "${parent_t6w}" "${1}"
}

##	fSweep_RunDir <parent> <dir var>: the run's own folder,
##	<parent>/YYYYmmDD-HHMMSS_NNN, with this process's PID in its run.pid. The
##	last part is a plain mkdir, never -p, so a planted one is never adopted, and
##	NNN counts up while the name is taken.
fSweep_RunDir(){
	local -r parent_k4p="${1%/}" stamp_k4p="$(date +%Y%m%d-%H%M%S)"
	local made_k4p="" n_k4p
	mkdir -p -- "${parent_k4p}" || return 1
	for ((n_k4p = 1; n_k4p <= 999; n_k4p++)); do
		printf -v made_k4p '%s/%s_%03d' "${parent_k4p}" "${stamp_k4p}" "${n_k4p}"
		# umask, since mkdir -m fails in Git Bash with the folder already made
		if (umask 077; mkdir -- "${made_k4p}") 2>/dev/null; then
			echo "$$" >"${made_k4p}/run.pid" || return 1
			printf -v "${2}" '%s' "${made_k4p}"
			return 0
		fi
	done
	echo "cleanup: couldn't make a run folder under ${parent_k4p}" >&2
	return 1
}

##	History:
##		- 20261222: Created, from sweep.bash's fSweep_RunDir.
##		- 20261222: A folder per account when silkterm is another account's.
##		- 20261222: umask rather than mkdir -m, which fails in Git Bash.
