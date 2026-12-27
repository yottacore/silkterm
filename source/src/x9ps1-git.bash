#!/usr/bin/env bash

# shellcheck disable=2004  ## Inappropriate complaining of "$/${} is unnecessary on arithmetic variables."
# shellcheck disable=2028  ## echo may not expand escape sequences. Use printf. (This is bad advice for ANSI escape sequences.)
# shellcheck disable=2034  ## Unused variables.
# shellcheck disable=2119  ## Disable confusing and inapplicable warning about function's $1 meaning script's $1.
# shellcheck disable=2154  ## Foo is referenced but not assigned.
# shellcheck disable=2155  ## Disable check to 'Declare and assign separately to avoid masking return values'.
# shellcheck disable=2120  ## OK with declaring variables that accept arguments, without calling with arguments (this is 'overloading').

##
##	WARNING: This script is maintained on github. Don't edit directly. https://github.com/jim-collier/x9ps1-git
##

##	Purpose:
##		This script can be set up to constantly keep the command prompt updated.
##		Normally it behaves much like standards PS1 prompts, but if it detects that
##		that it is in a git project folder, the prompt will show you the latest status
##		after every command.
##
##	Installation instructions:
##
##		1) Move this to some location in your path."
##
##		2) Add these two lines, verbatim, to the bottom of your ~./bashrc:"
##		   source x9ps1-git
##		   PROMPT_COMMAND='fX9ps1Git_SetPs1'
##
##		3) Exit your current terminal and open a new one."
##
##		The older one-liner, PROMPT_COMMAND='PS1=`x9ps1-git`', still works. But it starts
##		a new bash for every prompt, where the sourced form starts nothing outside a git
##		working tree, and only a subshell and git inside one.
##
##	Usage:
##
##		- If you want to revert to a typical linux terminal prompt at any time temporarily,
##		  set X9PS1_STANDARD=1.
##
##		- The prompt is colored blocks joined by arrows if an installed font has the arrow,
##		  U+E0B0, such as a Nerd Font. Otherwise it's plain text. Over ssh and in WSL the
##		  fonts are on the other side and can't be checked, so it's plain there too.
##
##		- To skip the check, set X9PS1_STYLE to powerline or plain.
##
##	Note:
##		If you run this script in a way not outlined above, and it produces garbage on the CLI,
##		just close the terminal and open up a new one.

##	Copyright and license:
##		x9ps1-git v1.0.1 build 1n3g16s,
##		Copyright © 2011-2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]
##		Licensed under The MIT License (MIT). Full text at:
##			https://mit-license.org/
##		SPDX-License-Identifier: MIT

##	History at bottom of script (maintained here in addition to source control)


## Text from git goes into PS1, which bash expands at every prompt. A branch named '$(cmd)' is legal, and would run.
## Root sees a '$' in a name as '#', since '\$' is the prompt's own uid escape; that is display only.
## A backslash takes 4, since bash goes over PS1 twice.
## Values come back through the variable named in $1, since a $( ) would cost a process. $3 is 1 if the locale was UTF-8 before the caller set the C one.
function fX9ps1Git_PromptSafe() {
	printf -v "${1}" '%s' ""
	## Bash gets UTF-8 right, so the letters can stay there. These 3 bytes are the euro sign in UTF-8, and aren't one letter in any double-byte locale.
	local isUtf8="${3:-0}"  || return 1
	if [[ $'\xe2\x82\xac' == ? ]]; then isUtf8=1; fi
	## In a double-byte locale, half a letter in front of a backslash takes the backslash for its other half, and the escape is gone. In the C locale every byte is a letter of its own.
	local LC_ALL=C  || return 1
	local val="${2:0:4096}"  || return 1
	val="${val//[[:cntrl:]]/}"
	val="${val//$'\xc2'[$'\x80'-$'\x9f']/?}"  ## U+0080 to U+009F. If one was taken out, the bytes around it could make another.
	if [[ "${isUtf8}" != "1" && "${val}" == *[\\\$\`]* ]]; then val="${val//[$'\x80'-$'\xff']/?}"; fi
	val="${val//\\/\\\\\\\\}"
	val="${val//\$/\\\$}"
	val="${val//\`/\\\`}"
	printf -v "${1}" '%s' "${val}"
}

## Puts the folder into the variable named by $1, as text for PS1. Bash's own \w has the double-byte trouble too, so it's only used for plain ASCII.
function fX9ps1Git_ShowPath() {
	printf -v "${1}" '%s' "?"
	local path="${PWD:-}"  isUtf8=0  || return 1
	if [[ $'\xe2\x82\xac' == ? ]]; then isUtf8=1; fi
	local LC_ALL=C  || return 1
	case "${path}" in *[!\ -~]*) ;; *) printf -v "${1}" '%s' "\\w"; return 0 ;; esac
	if [[ "${#HOME}" -gt 1 && "${path}/" == "${HOME}/"* ]]; then path="~${path#"${HOME}"}"; fi
	fX9ps1Git_PromptSafe "${1}" "${path}" "${isUtf8}"
}

## Moves the first line of the variable named by $2 to the one named by $1. In Shift-JIS bash can't find a line break in a pattern, so this is done in the C locale.
## Neither can be an integer variable. Bash does the math on what's put in one, and would run a $( ) in it.
function fX9ps1Git_TakeLine() {
	local LC_ALL=C  || return 1
	printf -v "${1}" '%s' "${!2%%$'\n'*}"
	printf -v "${2}" '%s' "${!2#*$'\n'}"
}

## Could $PWD be in a git working tree? File tests only, so most directories cost no process.
## A .git file counts too (worktrees, submodules). git walks the physical path, so a symlink
## on the way up means only git can say.
function fX9ps1Git_MaybeInRepo() {
	[[ -z "${GIT_DIR:-}" ]] || return 0
	local dir="${PWD:-}"
	[[ "${dir}" == /* ]] || return 0
	dir="${dir%/}"
	while true; do
		if [[ -e "${dir}/.git" || -L "${dir}" ]]; then return 0; fi
		if [[ -z "${dir}" ]]; then return 1; fi
		dir="${dir%/*}"
	done
}

## Is $1 a plain path on this computer? It says what's allowed rather than what isn't, since Windows has more ways to name a server than anyone can list. A server could answer 'git status' with another config than the one checked here.
## So a path has to be relative, or start with one slash, a drive letter and a slash, or a tilde. A name in it can't have any character that Windows doesn't allow.
function fX9ps1Git_IsLocalPath() {
	local path="${1}"  letters="abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ"  || return 1  ## Not A-Z, which has more in it in some locales
	case "${path}" in [${letters}]:[/\\]*) path="${path:2}" ;; esac
	case "${path}" in ""|[/\\]|*[/\\][/\\]*|*[[:cntrl:]:?*\"\<\>\|]*) return 1 ;; esac
	return 0
}

## The same, for a path that git reads from a file. To a Windows git, a path from the root is on the current drive. To this bash it's in Git's or MSYS2's own folder, so the wrong file could be checked.
function fX9ps1Git_IsLocalInFile() {
	fX9ps1Git_IsLocalPath "${1}" || return 1
	case "${1}" in [/\\]*) case "${OSTYPE:-}" in msys*|cygwin*) return 1 ;; esac ;; esac
	return 0
}

## Reads the path in file $2, after the text in $3, into the variable named by $1. Fails if it isn't a local one. Like git, it takes the whole file, without the line breaks at the end.
function fX9ps1Git_ReadPath() {
	local text=""  || return 1
	[[ -f "${2}" ]] || return 1
	## It only succeeds on a file that's too long, or has a null in it
	if { IFS= read -r -d '' -n 4096 text < "${2}"; } 2>/dev/null; then return 1; fi
	while [[ "${text}" == *[$'\r\n'] ]]; do text="${text%?}"; done
	[[ "${text}" == "${3:-}"* ]] || return 1
	text="${text#"${3:-}"}"
	fX9ps1Git_IsLocalInFile "${text}" || return 1
	printf -v "${1}" '%s' "${text}"
}

## Reads file $2 into the variable named by $1, which is left empty if there isn't a file. Fails if git shouldn't read it either, since a pipe could keep it waiting, and a link on Windows can name a server.
function fX9ps1Git_ReadFile() {
	local whole=""  || return 1
	printf -v "${1}" '%s' ""
	if [[ -L "${2}" ]]; then
		case "${OSTYPE:-}" in msys*|cygwin*) return 1 ;; esac
	elif [[ ! -e "${2}" ]]; then
		return 0
	fi
	[[ -f "${2}" ]] || return 1
	## The read only succeeds on a file that's over 1 MB, or has a null in it
	if { IFS= read -r -d '' -n 1048576 whole < "${2}"; } 2>/dev/null; then return 1; fi
	printf -v "${1}" '%s' "${whole}"
}

## Works out the path git would open for $2, which comes from a file in folder $3, and puts it in the variable named by $1. Fails if it isn't a local one.
function fX9ps1Git_FullPath() {
	local full="${2}"  || return 1
	fX9ps1Git_IsLocalInFile "${full}" || return 1
	case "${full}" in
		/*)  ;;
		[~]/*)  [[ -n "${HOME:-}" ]] || return 1; full="${HOME}/${full#??}" ;;
		[~]*|"%(prefix)"*)  return 1 ;;
		\\*|[A-Za-z]:*)  case "${OSTYPE:-}" in msys*|cygwin*) ;; *) full="${3}/${full}" ;; esac ;;
		*)  full="${3}/${full}" ;;
	esac
	printf -v "${1}" '%s' "${full}"
}

## Can git read file $1, a config, without going to a server? Each new git acts on more of the settings, some as soon as it reads them, so this goes by what a value looks like rather than by a list of names. A server's path has 2 slashes in a row, whatever is put in front of it. $2 is 1 for an included file, which can't have an include of its own.
## Fails too if a line or a value is over 4096 characters. Bash can take minutes to cut up a very long one. The time limit counts from the caller's began, and going over it sets the caller's isLate.
function fX9ps1Git_CheckConfig() {
	local text=""  item=""  name=""  path=""  || return 1
	local -a lines=()  || return 1
	local -i isPlain=1  || return 1
	fX9ps1Git_ReadFile text "${1}" || return 1
	set -f
	local IFS=$'\n'  || return 1
	# shellcheck disable=2206  ## Splitting it is the point. A here-string would need a temp file.
	lines=(${text})
	IFS=$' \t\n'
	if ((! ${#lines[@]})); then return 0; fi
	## Most configs don't have anything to look into, and then this doesn't need a process. The slashes can also be split up, by quotes or a backslash.
	for item in "${lines[@]}"; do
		if ((${#item} > 4096)); then return 1; fi
		case "${item}" in
			*\\*|*/[\"?]*|*\[[Ii][Nn][Cc][Ll][Uu][Dd][Ee]*)  isPlain=0 ;;
			$'\turl = '*)  ;;
			*//*)  isPlain=0 ;;
		esac
	done
	if ((SECONDS - began > 1)); then isLate=1; return 1; fi
	if ((isPlain)); then return 0; fi
	## Git takes the quotes out. Without a GIT_DIR that points nowhere, it would read this repository's config on its own, includes and all.
	while IFS= read -r -d '' item; do
		if [[ "${item}" == "whole" ]]; then return 0; fi
		if ((${#item} > 4096)); then return 1; fi
		if ((SECONDS - began > 1)); then isLate=1; return 1; fi
		name="${item%%$'\n'*}"
		item="${item:${#name}}"
		case "${name}" in
			include.path|includeif.*.path)
				if [[ "${2:-}" == "1" ]]; then return 1; fi
				## The condition about a remote's address only compares it
				case "${name}" in includeif.hasconfig:*) ;; *[/\\][/\\?]*) return 1 ;; esac
				fX9ps1Git_FullPath path "${item#?}" "${1%/*}" || return 1
				fX9ps1Git_CheckConfig "${path}" 1 || return 1
				continue ;;
			## Only for a fetch, or only text
			*.url|*.pushurl|branch.*|alias.*)  continue ;;
			## These change how git reads the rest, so not even a web address
			extensions.*)  ;;
			*)  case "${item}" in $'\n'http://*|$'\n'https://*|$'\n'ssh://*|$'\n'git://*) item="${item#*://}" ;; esac ;;
		esac
		case "${item}" in *[/\\][/\\?]*) return 1 ;; esac
	done < <(GIT_DIR=/dev/null command git --no-pager config -z -f - --no-includes --list < "${1}" 2>/dev/null && printf 'whole\0')
	return 1
}

## Looks at each file git would open on its own, before any git call that knows of the repository. Fails if there's something in one that git shouldn't see.
function fX9ps1Git_CheckFiles() {
	local file=""  text=""  line=""  path=""  || return 1
	local -i began=SECONDS  || return 1
	fX9ps1Git_CheckConfig "${common}/config" || return 1
	fX9ps1Git_CheckConfig "${gitDir}/config.worktree" || return 1
	## Git LFS has git read this one, with what it includes
	fX9ps1Git_CheckConfig "./.lfsconfig" || return 1
	## Folders with more of the repository's objects
	file="${common}/objects/info/alternates"
	fX9ps1Git_ReadFile text "${file}" || return 1
	if [[ -z "${text}" ]]; then return 0; fi
	while IFS= read -r line || [[ -n "${line}" ]]; do
		case "${line}" in ""|"#"*) continue ;; [~]*|"%(prefix)"*) line="./${line}" ;; esac
		fX9ps1Git_FullPath path "${line}" "${common}/objects" || return 1
		if [[ -e "${path}/info/alternates" || -L "${path}/info/alternates" ]]; then return 1; fi
		if ((SECONDS - began > 1)); then isLate=1; return 1; fi
	done < "${file}" || return 1
	return 0
}

## Goes to the top of the work tree, and makes that the work tree whatever core.worktree says. Puts the repository's folder in gitDir, and the one with its config in common.
## 'git status' goes to core.worktree before it reads the config, and 'git config' doesn't. An include can depend on the folder, so without this, one could see a command that the other didn't. It can depend on the environment too, so both get the same one.
function fX9ps1Git_GoToTop() {
	local last=""  line=""  || return 1
	## Only 'git config' heeds GIT_CONFIG. The next 2 keep a partial clone from fetching what it lacks, with a command its config can name.
	## The trace shows which repository git took. The C locale keeps it in English. In any other one, a Mac's git leaves a filter out of the list when its name isn't valid text, and runs it anyway.
	## The last one stops Git Bash from rewriting what looks like a path in an argument, such as the /dev/null in the command for Git LFS. So a git call here can't have an argument that needs the rewrite, such as a folder that starts with /c/.
	unset GIT_CONFIG GIT_TRACE GIT_TRACE2 && export GIT_NO_LAZY_FETCH=1 GIT_ALLOW_PROTOCOL=none GIT_TRACE_SETUP=1 LC_ALL=C MSYS2_ARG_CONV_EXCL="*" || return 1
	if [[ -n "${GIT_DIR:-}" ]]; then
		## A relative GIT_DIR is relative to this folder, so it only has to be made a whole path when the work tree is another folder.
		case "${GIT_DIR}" in /*|[A-Za-z]:*) ;; *) [[ "${GIT_WORK_TREE:-.}" == "." ]] || GIT_DIR="${PWD}/${GIT_DIR}" ;; esac
		CDPATH="" builtin cd -P "${GIT_WORK_TREE:-.}" >/dev/null 2>&1 || return 1
	else
		builtin cd -P . >/dev/null 2>&1 || return 1
		until [[ -f .git || -e .git/HEAD || -L .git/HEAD ]]; do
			## Git doesn't look above a bare repository, and the inside of a .git folder counts as one
			if [[ -e HEAD && -d objects && -d refs ]]; then return 1; fi
			last="${PWD}"
			if [[ -n "${last%/*}" && ":${GIT_CEILING_DIRECTORIES:-}:" == *":${last%/*}:"* ]]; then return 1; fi
			builtin cd .. >/dev/null 2>&1 || return 1
			if [[ "${PWD}" == "${last}" ]]; then return 1; fi
		done
	fi
	## This isn't the whole path, since Git Bash doesn't turn one with a quote or a bracket in it into a Windows path, and then git can't find it.
	export GIT_WORK_TREE="."
	## Of the folders the user picked, only the start can name a server.
	for last in "${PWD}" "${GIT_DIR:-}" "${GIT_COMMON_DIR:-}"; do
		if [[ -n "${last}" ]]; then fX9ps1Git_IsLocalPath "${last:0:3}x" || return 1; fi
	done
	gitDir="${GIT_DIR:-.git}"
	if [[ -f "${gitDir}" ]]; then
		fX9ps1Git_ReadPath line "${gitDir}" "gitdir: " || return 1
		case "${line}" in [/\\]*|[A-Za-z]:*) gitDir="${line}" ;; *) gitDir="${gitDir%"${gitDir##*/}"}${line}" ;; esac
	fi
	## Git is told where the config is, so it doesn't look for a commondir itself. It could find one that was missed here, since Git for Windows and this bash don't read every path the same.
	common="${GIT_COMMON_DIR:-}"
	if [[ -z "${common}" ]]; then
		common="${gitDir}"
		if [[ -e "${gitDir}/commondir" || -L "${gitDir}/commondir" ]]; then
			fX9ps1Git_ReadPath line "${gitDir}/commondir" || return 1
			case "${line}" in [/\\]*|[A-Za-z]:*) common="${line}" ;; *) common="${gitDir}/${line}" ;; esac
		fi
		export GIT_COMMON_DIR="${common}"
	fi
	return 0
}

## Ends the git with the process ID in $1, and everything it started. Otherwise a git-lfs goes on without it, and so does the git that git-lfs started.
function fX9ps1Git_End() {
	local all="${1}"  last=""  || return 1
	local -a found=()  || return 1
	local -i i=0  || return 1
	local IFS=$' \t\n'  || return 1
	## This bash can't see what a Windows git started, but Windows can
	case "${OSTYPE:-}" in msys*|cygwin*)
		if { IFS= read -r last < "/proc/${1}/winpid"; } 2>/dev/null; then MSYS2_ARG_CONV_EXCL="*" taskkill /F /T /PID "${last}" >/dev/null 2>&1; fi
		last="${all}" ;;
	esac
	## They're stopped first, so that none can start another while they're being looked up. Without a ps, only the first one is ended.
	# shellcheck disable=2086,2207  ## Splitting them is the point, and they're all numbers.
	until [[ "${all}" == "${last}" ]]; do
		last="${all}"
		kill -STOP ${all} 2>/dev/null
		found=($(exec ps -A -o ppid= -o pid= 2>/dev/null))
		for ((i = 0; i + 1 < ${#found[@]}; i += 2)); do
			case " ${all} " in
				*" ${found[i + 1]} "*)  ;;
				*" ${found[i]} "*)  all="${all} ${found[i + 1]}" ;;
			esac
		done
	done
	# shellcheck disable=2086
	kill -9 ${all} 2>/dev/null
}

## Fills gitRemotes with the settings that name a remote, and gitArgs with options that keep 'git status' from running any command the repository's own config names. Fails if there's one that can't be turned off.
function fX9ps1Git_ReadConfig() {
	local keys='^(filter\.|lfs\.(storage$|extension\.)|core\.bare$|extensions\.partialclone$|branch\..*\.remote$|remote\..*\.(url|promisor|partialclonefilter)$|x9ps1\.end$)'  tab=$'\t'  nl=$'\n'  || return 1
	local text=""  line=""  scope=""  name=""  var=""  end=""  || return 1
	local plain="abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789._/+-"  || return 1
	local -a how=(-d "")  lines=()  || return 1
	local -i hasLfs=0  skipLfs=0  isPartial=0  isBare=0  isWhole=0  began=SECONDS  || return 1
	gitArgs=(--no-optional-locks -c core.fsmonitor=false -c status.renames=false)  ## A search for renames can read files a partial clone doesn't have.
	## Bash 5 can read more than a byte at a time, which matters with a couple thousand branches
	if ((BASH_VERSINFO[0] >= 5)); then how=(-N 100000000); fi
	## Git before 2.26 can't say whose setting it is, so there every filter counts as the repository's.
	for scope in --show-scope ""; do
		if [[ -n "${scope}" && -n "${__x9ps1Git_NoScopes:-}" ]]; then continue; fi
		## Git lists this one last, and nobody else knows the number. Bash 3.2 can't tell how a git in the background ended, or if it did, so this line shows that the list is whole.
		end="x9ps1.end ${RANDOM}${RANDOM}${RANDOM}"
		IFS= read -r -t 2 "${how[@]}" text < <(exec git -c "${end/ /=}" config ${scope:+"${scope}"} --get-regexp "${keys}" 2>&1)
		if [[ "${text}" == *"${nl}${scope:+"command${tab}"}${end}${nl}" ]]; then isWhole=1; break; fi
		if ((SECONDS - began > 1)); then fX9ps1Git_End "${!}"; isLate=1; return 1; fi
		if [[ "${text}" != *"unknown option"*"show-scope"* ]]; then return 1; fi
		__x9ps1Git_NoScopes=1
		echo "noscopes"
	done
	if ((! isWhole)); then return 1; fi
	## Git goes up to a parent repository when it doesn't accept this one, and the parent wasn't checked. The trace has the one it took.
	line="${text#*" setup: git_dir: "}"
	line="${line%%"${nl}"*}"
	if [[ "${line}" == ".git" ]]; then [[ "${gitDir}" == ".git" || "${gitDir}" == */.git ]] || return 1
	else                               [[ "${line}" -ef "${gitDir}" ]] || return 1
	fi
	## The settings start after the trace. Bash uses these 2 characters for itself, and an old bash can lose them when it splits text. Then a filter's name would come out wrong.
	text="${text#*" setup: prefix: "}"
	text="${text#*"${nl}"}"
	case "${text}" in *[$'\x01'$'\x7f']*) return 1 ;; esac
	set -f
	local IFS="${nl}"  || return 1
	# shellcheck disable=2206  ## Splitting it is the point. A here-string would need a temp file.
	lines=(${text})
	IFS=$' \t\n'
	## Each setting starts a line, whatever its value has in it. A line that doesn't start as one of the settings asked for means no git part.
	for line in "${lines[@]}"; do
		scope=""
		case "${line}" in
			"warning: "*)  continue ;;  ## Such as for a global config it can't open. No setting starts like that.
			"command${tab}${end}"|"${end}")  continue ;;
			"system${tab}"*|"global${tab}"*|"command${tab}"*|"local${tab}"*|"worktree${tab}"*)
				scope="${line%%"${tab}"*}"
				line="${line#*"${tab}"}" ;;
			*)  if [[ -z "${__x9ps1Git_NoScopes:-}" ]]; then return 1; fi ;;
		esac
		case "${line}" in
			lfs.storage|"lfs.storage "*|lfs.extension.*)  skipLfs=1 ;;
			filter.*)
				## Only the name is used, never the value. Taking lfs off the front of it ignores nocasematch, where a == doesn't, and a filter called LFS isn't Git LFS.
				name="${line#filter.}"
				name="${name%% *}"
				var="${name##*.}"
				name="${name%".${var}"}"
				if [[ -n "${name}" && -z "${name#lfs}" ]]; then hasLfs=1; continue; fi
				case "${scope}" in system|global|command) continue ;; esac
				if [[ -z "${name}" || "${name}" == "${var}" || "${name}" == *[!${plain}]* ]]; then return 1; fi
				## About 50 filters, since too many won't fit in one command
				if ((${#gitArgs[@]} > 300)); then return 1; fi
				gitArgs+=(-c "filter.${name}.clean=" -c "filter.${name}.process=" -c "filter.${name}.required=false") ;;
			core.bare|"core.bare "*)
				case "${scope}" in system|global|command) continue ;; esac
				case "${line#core.bare }" in [Ff]alse|FALSE|[Nn]o|NO|[Oo]ff|OFF|0|"") ;; *) isBare=1 ;; esac ;;
			## Any one of these makes git fetch, whoever set it. They're checked before the next line, since a remote's name can have '.url ' in it.
			extensions.partialclone|"extensions.partialclone "*|remote.*.promisor|remote.*".promisor "*|remote.*.partialclonefilter|remote.*".partialclonefilter "*)  isPartial=1 ;;
			branch.*".remote "*|remote.*".url "*)  gitRemotes+=("${line}") ;;
			*)  return 1 ;;
		esac
	done
	## A bare repository doesn't have files to show, but a work tree added to one does.
	if ((isBare)); then
		line=""
		if [[ -f .git ]]; then IFS= read -r line < .git || true; fi
		if [[ "${line}" != *[/\\]worktrees[/\\]* ]]; then return 1; fi
	fi
	## Git before 2.45 may not heed GIT_NO_LAZY_FETCH, and GIT_ALLOW_PROTOCOL doesn't stop a credential helper. That git doesn't know this option either, so it quits with an error.
	if ((isPartial)); then gitArgs+=(--no-lazy-fetch); fi
	## Git LFS runs any extension the config names, so it gets its standard commands and doesn't see the config. Then it can't know of an extension or a storage folder set up on purpose either, and would store a second copy of the file, so it's turned off for those.
	if ((skipLfs)); then
		gitArgs+=(-c filter.lfs.clean= -c filter.lfs.process= -c filter.lfs.required=false)
	elif ((hasLfs)); then
		gitArgs+=(-c "filter.lfs.clean=GIT_CONFIG=/dev/null git-lfs clean -- %f" -c "filter.lfs.process=GIT_CONFIG=/dev/null git-lfs filter-process" -c filter.lfs.required=false)
	fi
	return 0
}

## The branch, whether everything's committed, and where it stands against its upstream, from one 'git status'. The porcelain form is the same in every language, where the plain status text is different than that, since it's translated.
## A pipe in the work tree could keep git waiting for good, so it gets 5 seconds.
function fX9ps1Git_ReadStatus() {
	local line=""  || return 1
	local -i began=SECONDS  left=5  || return 1
	## The header lines all start with '#' and come first. Any other line is a change, and one is enough. A submodule has a config of its own, so git doesn't look inside for edits.
	while ((left > 0)) && IFS= read -r -t "${left}" line; do
		case "${line}" in
			"# branch.head "*)  gitBranch="${line#"# branch.head "}" ;;
			"# branch.ab +"*)   gitAheadBehind="${line#"# branch.ab +"}" ;;
			"#"*)  ;;
			*)  isCommitted=0; break ;;
		esac
		left=$((5 + began - SECONDS))
	done < <(exec git "${gitArgs[@]}" status --porcelain=v2 --branch --ignore-submodules=dirty 2>/dev/null)
	if ((isCommitted && SECONDS - began > 4)); then fX9ps1Git_End "${!}"; isLate=1; return 1; fi
	[[ -n "${gitBranch}" && "${#gitBranch}" -le 4096 ]]
}

## Everything that needs git. Prints "shown" and then a line each for the branch, whether it's all committed, how far ahead of its upstream and how far behind, and the remote's address. Without an upstream the 2 counts are empty. If git took too long, it prints "late" and the folder instead. Either can have "noscopes" before it.
## Meant for a $( ), so that none of it stays in the shell. The time limits need git in the background, and in the shell itself that would change $!, which is the user's last job.
function fX9ps1Git_Ask() {
	local gitDir=""  common=""  gitBranch=""  gitAheadBehind=""  remote=""  url=""  line=""  name=""  || return 1
	local -a gitArgs=()  gitRemotes=()  || return 1
	local -i isCommitted=1  isLate=0  || return 1
	fX9ps1Git_GoToTop || return 1
	## It took too long here less than a minute ago
	if [[ "${__x9ps1Git_LateRepo:-}" == "${PWD}/" ]] && ((__x9ps1Git_LateUntil > SECONDS && __x9ps1Git_LateUntil <= SECONDS + 60)); then return 1; fi
	if ! { fX9ps1Git_CheckFiles && fX9ps1Git_ReadConfig && fX9ps1Git_ReadStatus; }; then
		if ((isLate)); then printf 'late\n%s/\n' "${PWD}"; fi
		return 1
	fi
	## The remote the branch tracks, else origin, else the first one by name, as 'git remote' lists them. None is fine too.
	if ((${#gitRemotes[@]})); then
		if [[ "${gitBranch}" != "(detached)" ]]; then
			for line in "${gitRemotes[@]}"; do
				case "${line}" in "branch.${gitBranch}.remote "*) remote="${line#"branch.${gitBranch}.remote "}"; break ;; esac
			done
		fi
		if [[ -z "${remote}" || "${remote}" == "." ]]; then
			remote=""
			for line in "${gitRemotes[@]}"; do
				name="${line%% *}"
				[[ "${name}" == remote.*.url ]] || continue
				name="${name#remote.}"
				name="${name%.url}"
				if [[ "${name}" == "origin" ]]; then remote="origin"; break; fi
				if [[ -z "${remote}" || "${name}" < "${remote}" ]]; then remote="${name}"; fi
			done
		fi
		if [[ -n "${remote}" ]]; then
			for line in "${gitRemotes[@]}"; do
				case "${line}" in "remote.${remote}.url "*) url="${line#"remote.${remote}.url "}"; break ;; esac
			done
		fi
	fi
	line=""
	if [[ -n "${gitAheadBehind}" ]]; then line="${gitAheadBehind##*-}"; fi
	url="${url#*@}"  ## An ssh remote nearly always starts with 'git@', so it's left off.
	printf '%s\n' shown "${gitBranch}" "${isCommitted}" "${gitAheadBehind%% *}" "${line}" "${url}"
}

## Should the prompt be powerline blocks? X9PS1_STYLE says, or else whether an installed font has the arrow.
function fX9ps1Git_WantsBlocks() {
	case "${X9PS1_STYLE:-}" in
		"powerline")  return 0 ;;
		?*)           return 1 ;;
	esac
	## The text console can't use these fonts, and over ssh or in WSL the terminal's fonts are on another system.
	case "${TERM:-dumb}" in dumb|linux) return 1 ;; esac
	if [[ -n "${SSH_CONNECTION:-}${SSH_TTY:-}${WSL_DISTRO_NAME:-}" ]]; then return 1; fi
	## fc-list is a process, so a sourced copy asks it once.
	if [[ -z "${__x9ps1Git_HasArrow:-}" ]]; then
		__x9ps1Git_HasArrow=0
		if command -v fc-list >/dev/null 2>&1 && [[ -n "$(exec fc-list ':charset=e0b0' family 2>/dev/null)" ]]; then __x9ps1Git_HasArrow=1; fi
	fi
	[[ "${__x9ps1Git_HasArrow}" == "1" ]]
}

## Adds one powerline block to the prompt in the variable named by $1. $2 names the one with the last block's background, empty before the first.
## $3 is the background code, $4 the text color, and $5 the text.
function fX9ps1Git_AddBlock() {
	local built="${!1}"
	local -r lastBg="${!2}"
	local -r arrow=$'\xee\x82\xb0'  ## U+E0B0 as bytes, since bash 3.2 has no \u
	## An arrow is the last block's background, drawn as text on this one. The codes for the 2 are 10 apart, 48;5;n and 38;5;n included.
	if [[ -n "${lastBg}" ]]; then built="${built}\\[\\e[0;$((${lastBg%%;*} - 10))${lastBg#"${lastBg%%;*}"};${3}m\\]${arrow}"; fi
	built="${built}\\[\\e[0;${4};${3}m\\] ${5} "
	printf -v "${1}" '%s' "${built}"
	printf -v "${2}" '%s' "${3}"
}

## Closes the last block with an arrow onto the terminal's own background.
function fX9ps1Git_EndBlocks() {
	local -r arrow=$'\xee\x82\xb0'
	printf -v "${1}" '%s' "${!1}\\[\\e[0;$((${2%%;*} - 10))${2#"${2%%;*}"}m\\]${arrow}\\[\\e[0m\\]"
}

function fX9ps1Git_Build() {

	local pathText=""
	fX9ps1Git_ShowPath pathText || true

	## Early exit if user overrides with "standard prompt" environment variable
	if [[ "${X9PS1_STANDARD:-}" == "1" ]]; then
		## Standard Debian-style prompt. tput is a process, so a sourced copy asks it once.
		if [[ -z "${__x9ps1Git_HasColor:-}" ]]; then
			__x9ps1Git_HasColor=0
			if [[ -x /usr/bin/tput ]] && tput setaf 1 >&/dev/null; then __x9ps1Git_HasColor=1; fi
		fi
		if [[ "${__x9ps1Git_HasColor}" == "1" ]]; then
			printf -v "${1}" '%s' "${debian_chroot:+(${debian_chroot})}\[\033[01;32m\]\u@\h\[\033[00m\]:\[\033[01;34m\]${pathText}\[\033[00m\]\$ "
		else
			printf -v "${1}" '%s' "${debian_chroot:+(${debian_chroot})}\u@\h:${pathText}\$ "
		fi
		return 0
	fi

	## Quick options
	local -ri addArrowToEnd=1
	local -ri addNewlineToEnd=0

	## PS1 elements
	local -r UserName="\u"
	local -r HostName="\h"
	local -r WorkingDir="${pathText}"
	local -r UsrOrRootDecorator="\\\$"
	local -r Time24="\D{%a} \t"  ## Such as "Mon 14:05:09", with the day in the locale's language
	local -r Time12="\@"
	local -r Newline="\\n"
	local -r EscBegin="\\["
	local -r EscEnd="\\]"
	local -r ColorBegin="${EscBegin}\\e["
	local -r ColorEnd="m${EscEnd}"
	local -r colorRESET="${ColorBegin}0${ColorEnd}"

	## Unicode symbols
#	local -r unicodeXmark="\\xe2\\x9c\\x98"      ## ✘
#	local -r unicodeCheckmark="\\xe2\\x9c\\x94"  ## ✔
	local -r unicodeXmark="✘"
	local -r unicodeCheckmark="✔"
	local -r unicodeUp="↑"
	local -r unicodeDown="↓"
	## No font a Mac ships has U+1F846, so it drew as an empty box there.
	local unicodeArrow="🡆"
	if [[ "${OSTYPE:-}" == darwin* ]]; then unicodeArrow="➜"; fi

	## Styles and background colors (sorf of mutually exclusive)
	local -r styleRegular="    0"
	local -r styleLight="      1"
	local -r styleDim="        2"
	local -r styleBold="       1"
	local -r styleItalic="     3"
	local -r styleUnderline="  4"
	local -r styleBlink="      5"
	local -r styleReverse="    7"
#	local styleLightReverse=" 10"
	local -r bgRed="          41"
	local -r bgGreen="        42"
	local -r bgYellow="       43"
	local -r bgBlue="         44"
	local -r bgPurple="       45"
	local -r bgCyan="         46"
	local -r bgWhite="        47"

	## Colors
	local -r fgBlack="        30"
	local -r fgRed="          31"
	local -r fgGreen="        32"
	local -r fgYellow="       33"
	local -r fgBlue="         34"
	local -r fgPurple="       35"
	local -r fgCyan="         36"
	local -r fgWhite="        37"
	local -r fgOrange="       38;5;215"  ## Pastel. Any 256-color number works this way.

	## Specific element colors "${STYLE} ${COLOR}"; Spaces are OK for visual formatting, will be removed later.
	local colorUsername="         ${styleRegular}     ; ${fgGreen}   "
	local colorAt="               ${styleDim}         ; ${fgWhite}   "
	local colorColon="            ${styleDim}         ; ${fgWhite}   "
	local colorPath="             ${styleRegular}     ; ${fgWhite}   "
	local colorDecorator="        ${styleDim}         ; ${fgWhite}   "
	local colorRepo="             ${styleRegular}     ; ${fgPurple}  "
	local colorBranch="           ${styleLight}       ; ${fgCyan}    "
	local colorMiscDelim="        ${styleDim}         ; ${fgWhite}   "
	local colorTime="             ${styleDim}         ; ${fgCyan}    "
	local colorAttn="             ${styleLight}       ; ${fgGreen}   "


	## Unique hostname colors, with default; feel free to add, change, delete
	local colorHostname=""
	case "${HOSTNAME}" in
#		"myserver")  colorHostname="${styleBold}   ; ${fgRed}"      ;;
		*)           colorHostname="${styleLight}  ; ${fgWhite} "   ;;
	esac


	## Repo status
	local colorStatus_Yes="       ${styleReverse}     ; ${fgGreen}   "
	local colorStatus_Not="       ${styleReverse}     ; ${fgRed}     "

	## The powerline host block uses the host's color above as its background. White is the default there, so it's teal here, to go with the other blocks.
	local hostBg="${colorHostname//[!0-9;]/}"
	if [[ "${hostBg}" == *"38;5;"* ]]; then
		hostBg="48;5;${hostBg##*;}"
	else
		hostBg="${hostBg##*;}"
		if [[ -z "${hostBg}" || "${hostBg}" == "37" ]]; then hostBg="48;2;44;100;104"
		else                                                   hostBg=$((hostBg + 10))
		fi
	fi

	## Clean up and properly format
	local -r colorUsername="${ColorBegin}${colorUsername// /}${ColorEnd}"
	local -r colorAt="${ColorBegin}${colorAt// /}${ColorEnd}"
	local -r colorHostname="${ColorBegin}${colorHostname// /}${ColorEnd}"
	local -r colorColon="${ColorBegin}${colorColon// /}${ColorEnd}"
#	local -r colorPath="${colorRESET}"
	local -r colorPath="${ColorBegin}${colorPath// /}${ColorEnd}"
	local -r colorDecorator="${ColorBegin}${colorDecorator// /}${ColorEnd}"
	local -r colorRepo="${ColorBegin}${colorRepo// /}${ColorEnd}"
	local -r colorBranch="${ColorBegin}${colorBranch// /}${ColorEnd}"
	local -r colorMiscDelim="${ColorBegin}${colorMiscDelim// /}${ColorEnd}"
	local -r colorTime="${ColorBegin}${colorTime// /}${ColorEnd}"
	local -r colorStatus_Yes="${ColorBegin}${colorStatus_Yes// /}${ColorEnd}"
	local -r colorStatus_Not="${ColorBegin}${colorStatus_Not// /}${ColorEnd}"
	local -r colorAttn="${ColorBegin}${colorAttn// /}${ColorEnd}"

	## Used later
	local encodedPartial_Repo=""
	local encodedPartial_Branch=""
	local encodedPartial_GitStatus=""
	local final_Git=""
	local blockRepo=""  blockBranch=""  blockBranchBg=""  blockBranchText=""

	## Generate fully encoded primitives
	local -r final_Time="${colorTime}${Time24}${colorRESET}"
	local -r final_Username="${colorUsername}${UserName}${colorRESET}"
	local -r final_Hostname="${colorHostname}${HostName}${colorRESET}"
	local -r final_delim_At="${colorAt}@${colorRESET}"
	local -r final_delim_Colon="${colorColon}:${colorRESET}"
	local -r final_delim_Bullet="${colorMiscDelim}•${colorRESET}"
	local -r final_Path="${colorPath}${WorkingDir}${colorRESET}"
	local -r final_UserOrRootDecorator="${colorDecorator}${UsrOrRootDecorator}${colorRESET}"
	local -r final_BracketL="${colorMiscDelim}[${colorRESET}"
	local -r final_BracketR="${colorMiscDelim}]${colorRESET}"

	## Only file tests until a .git turns up, then a $( ) that runs git twice, or 3 times for some configs.
	if fX9ps1Git_MaybeInRepo && command -v git >/dev/null 2>&1; then

		local -r nl=$'\n'
		local gitAnswer=""  answerLine=""
		gitAnswer="$(fX9ps1Git_Ask)${nl}" || true
		fX9ps1Git_TakeLine answerLine gitAnswer || true
		if [[ "${answerLine}" == "noscopes" ]]; then
			__x9ps1Git_NoScopes=1
			fX9ps1Git_TakeLine answerLine gitAnswer || true
		fi
		if [[ "${answerLine}" == "late" ]]; then
			__x9ps1Git_LateRepo="${gitAnswer%?}"
			__x9ps1Git_LateUntil=$((SECONDS + 60))
		elif [[ "${answerLine}" == "shown" ]]; then

			## The $( ) takes off the line breaks at the end, so there have to be enough again
			gitAnswer="${gitAnswer}${nl}${nl}${nl}${nl}"
			local gitBranch=""  gitAhead=""  gitBehind=""  gitRepo=""  safeText=""
			local -i isCommitted=0  isInSyncWithUpstream=0
			fX9ps1Git_TakeLine gitBranch gitAnswer
			fX9ps1Git_TakeLine answerLine gitAnswer
			if [[ "${answerLine}" == "1" ]]; then isCommitted=1; fi
			fX9ps1Git_TakeLine gitAhead gitAnswer
			fX9ps1Git_TakeLine gitBehind gitAnswer
			fX9ps1Git_TakeLine gitRepo gitAnswer

			## No upstream means there's nothing to be level with.
			if [[ -n "${gitAhead}" && "${gitAhead}" != *[!0-9]* && -n "${gitBehind}" && "${gitBehind}" != *[!0-9]* ]]; then
				gitAhead=$((10#${gitAhead}))
				gitBehind=$((10#${gitBehind}))
				isInSyncWithUpstream=$((gitAhead == 0 && gitBehind == 0))
			else
				gitAhead=0
				gitBehind=0
			fi

			## Encoded repo and branch
			if [[ -n "${gitRepo}" ]]; then
				fX9ps1Git_PromptSafe safeText "${gitRepo}"
				encodedPartial_Repo="${colorRepo}${safeText}${colorRESET}"
				blockRepo="${safeText}"
			fi
			if [[ -n "${gitBranch}" ]]; then
				fX9ps1Git_PromptSafe safeText "${gitBranch}"
				encodedPartial_Branch="${colorBranch}${safeText}${colorRESET}"
				blockBranch="${safeText} "
			fi

			## The powerline branch block says the same as the marks below, and is green once everything is committed
			if ((isCommitted));          then blockBranch="${blockBranch}${unicodeCheckmark}"; blockBranchBg="48;2;122;184;130"; blockBranchText="38;5;16"
			else                              blockBranch="${blockBranch}${unicodeXmark}";     blockBranchBg="48;2;160;62;62"; blockBranchText="38;5;231"
			fi
			if ((isInSyncWithUpstream)); then blockBranch="${blockBranch}${unicodeCheckmark}"
			else                              blockBranch="${blockBranch}${unicodeXmark}"
			fi
			if ((gitAhead || gitBehind)); then blockBranch="${blockBranch} "; fi
			((gitAhead == 0))  || blockBranch="${blockBranch}${unicodeUp}${gitAhead}"
			((gitBehind == 0)) || blockBranch="${blockBranch}${unicodeDown}${gitBehind}"

			## Encoded status
			if ((isCommitted));          then encodedPartial_GitStatus="${colorStatus_Yes}${unicodeCheckmark}"
			else                              encodedPartial_GitStatus="${colorStatus_Not}${unicodeXmark}"
			fi
			if ((isInSyncWithUpstream)); then encodedPartial_GitStatus="${encodedPartial_GitStatus}${colorStatus_Yes}${unicodeCheckmark}"
			else                              encodedPartial_GitStatus="${encodedPartial_GitStatus}${colorStatus_Not}${unicodeXmark}"
			fi
			encodedPartial_GitStatus="${encodedPartial_GitStatus}${colorRESET}"
			if ((gitAhead || gitBehind)); then
				encodedPartial_GitStatus="${encodedPartial_GitStatus} ${colorAttn}"
				((gitAhead == 0))  || encodedPartial_GitStatus="${encodedPartial_GitStatus}${unicodeUp}${gitAhead}"
				((gitBehind == 0)) || encodedPartial_GitStatus="${encodedPartial_GitStatus}${unicodeDown}${gitBehind}"
				encodedPartial_GitStatus="${encodedPartial_GitStatus}${colorRESET}"
			fi

			## Assemble git part of final encoded prompt
			local -a tmpArray=()
			tmpArray+=(" ")
			tmpArray+=("${final_BracketL}")
			tmpArray+=(" ")
			[[ -n "${encodedPartial_Repo}" ]] && tmpArray+=("${encodedPartial_Repo}")
			if [[ -n "${encodedPartial_Branch}"    ]]; then
				[[ -n "${encodedPartial_Repo}" ]] && tmpArray+=("${final_delim_Colon}")
				tmpArray+=("${encodedPartial_Branch}")
			fi
			if [[ -n "${encodedPartial_GitStatus}" ]]; then
				[[ -n "${encodedPartial_Repo}${encodedPartial_Branch}" ]] && tmpArray+=(" ")  ## tmpArray+=("${final_delim_Bullet}")
				tmpArray+=("${encodedPartial_GitStatus}")
			fi
			tmpArray+=(" ")
			tmpArray+=("${final_BracketR}")
			local tmpStr=""
			local -i i=0
			for (( i=0; i < ${#tmpArray[@]}; i++ )); do tmpStr="${tmpStr}${tmpArray[i]}"; done
			local -r final_Git="${tmpStr}"  ## Lock previously devined final_Git

		fi
	fi

	####
	#### Build final output string

	local -a tmpArray=()
	if fX9ps1Git_WantsBlocks; then
		## The block colors, and white or black text on them, are fixed, since a theme's own colors can be too close to each other. These, the branch's 2, and the default host's were picked to go with the path's blue.
		## They have to match in 3 places: x9ps1-git, SilkTerm's copy of it, and the prompt in SilkTerm's shell_integration.ps1. Only the colors given to a host by name can differ.
		local -r white="38;5;231"
		## A host's own color is one of the theme's, and so is its text. A 256-color one is taken to be light.
		local -r onDark=97  onLight=30
		local blocks=""  blockBg=""  hostText="${onDark}"
		case "${hostBg}" in 42|43|46|47|10[1-7]|"48;5;"*) hostText="${onLight}" ;; "48;2;"*) hostText="${white}" ;; esac
		fX9ps1Git_AddBlock blocks blockBg "48;2;66;70;80" "${white}"  "${Time24}"
		fX9ps1Git_AddBlock blocks blockBg "${hostBg}" "${hostText}"  "${UserName}@${HostName}"
		fX9ps1Git_AddBlock blocks blockBg "48;2;56;88;134" "${white}"  "${WorkingDir}"
		if [[ -n "${blockRepo}"   ]]; then fX9ps1Git_AddBlock blocks blockBg "48;2;104;82;138" "${white}" "${blockRepo}"; fi
		if [[ -n "${blockBranch}" ]]; then fX9ps1Git_AddBlock blocks blockBg "${blockBranchBg}" "${blockBranchText}" "${blockBranch}"; fi
		fX9ps1Git_EndBlocks blocks "${blockBg}"
		tmpArray+=("${blocks}")
	else
		tmpArray+=("${final_Time}")
		tmpArray+=(" ")
		tmpArray+=("${final_Username}")
		tmpArray+=("${final_delim_At}")
		tmpArray+=("${final_Hostname}")
		tmpArray+=("${final_delim_Colon}")
		tmpArray+=("${final_Path}")
		tmpArray+=("${final_Git}")
	fi
	if [[ -n "${final_Git}" ]]; then
		((addArrowToEnd))  &&  tmpArray+=("\n${colorAttn}${unicodeArrow}${colorRESET}")
	fi
	if ((addNewlineToEnd)); then
		tmpArray+=("${Newline}")
	else
		tmpArray+=(" ")
	fi
	tmpArray+=("${final_UserOrRootDecorator}")
	tmpArray+=(" ")

	local tmpStr=""
	local -i i=0
	for (( i=0; i < ${#tmpArray[@]}; i++ )); do tmpStr="${tmpStr}${tmpArray[i]}"; done

	## Final return value
	printf -v "${1}" '%s' "${tmpStr}"

}

## What PROMPT_COMMAND calls, once this file is sourced.
function fX9ps1Git_SetPs1() {
	fX9ps1Git_Build PS1
}

## Sourced: define the functions and nothing else, and leave the caller's shell options alone.
if [[ "${BASH_SOURCE[0]}" != "${0}" ]]; then return 0; fi

set -e
set -E

declare x9ps1Text=""
fX9ps1Git_Build x9ps1Text
printf '%s\n' "${x9ps1Text}"

set +eE


##	History at bottom of script (maintained here in addition to source control)
##		- 20201001 JC: Created.
##		- 20220501 JC: Fixed instruction #2.
##		- 20220502 JC:
##			- Project no longer needs to be in a path with 'git' in it. (That was weird.)
##			- Improved readability for custom hostname formatting.
##		- 20230920 JC: Added easy option to add newline to end.
##		- 20260508 JC:
##			- Set $addNewlineToEnd=0. I'll probably soon realize why it was =1.
##			- Added $addArrowToEnd to easily add or remove the post-git status arrow.
##		- 20260621 JC:
##			- Chanced license from GPLv3 to MIT.
##			- Added X9PS1_STANDARD flag.
##		- 20260915 JC: Branch and remote names are escaped before going into PS1. A name holding $(...) or backticks ran as a command at every prompt.
##		- 20260917 JC: Git part shows with any remote or none, reads the porcelain status, and shows ahead/behind counts.
##		- 20261006 JC: Can be sourced, then PROMPT_COMMAND calls fX9ps1Git_SetPs1. Outside a git working tree it starts no process, and inside one only two git calls.
##		- 20261007 JC: On macOS the arrow before the second line is U+279C, since no Mac font has U+1F846.
##		- 20261222 JC: Added the powerline style, used when a font has the arrow or X9PS1_STYLE=powerline. Commands a repository's config names are turned off, such as core.fsmonitor or a filter. Hosts can have a 256-color color.
##		- 20261223 JC: Fixed more ways for a downloaded repository to run a command, have git open a path on a server, or keep the prompt waiting. Git runs from a subshell with a time limit, which is one more process.
