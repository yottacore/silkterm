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
##		working tree, and only git itself inside one.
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
## Values come back through the variable named in $1, since a $( ) would cost a process.
function fX9ps1Git_PromptSafe() {
	local val="${2//[[:cntrl:]]/}"
	val="${val//\\/\\\\\\\\}"
	val="${val//\$/\\\$}"
	val="${val//\`/\\\`}"
	printf -v "${1}" '%s' "${val}"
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

## The value of key $2 in $3, which is 'git config --get-regexp' output, with or without scopes.
## Line by line, since cutting it out of the whole text took seconds with a couple thousand branches.
function fX9ps1Git_ConfigValue() {
	local -r tab=$'\t'
	local line=""
	printf -v "${1}" '%s' ""
	while IFS= read -r line; do
		case "${line}" in
			"${2} "*|[a-z]*"${tab}${2} "*)
				printf -v "${1}" '%s' "${line#*"${2} "}"
				return 0 ;;
		esac
	done <<< "${3}"
}

## Is $1 a plain path on this computer? It says what's allowed rather than what isn't, since Windows has more ways to name a server than anyone can list. A server could answer 'git status' with another config than the one checked here.
## So a path has to be relative, or start with one slash, a drive letter and a slash, or a tilde. A name in it can't have any character that Windows doesn't allow.
function fX9ps1Git_IsLocalPath() {
	local path="${1}"  letters="abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ"  || return 1  ## Not A-Z, which has more in it in some locales
	case "${path}" in [${letters}]:[/\\]*) path="${path:2}" ;; esac
	case "${path}" in ""|[/\\]|*[/\\][/\\]*|*[[:cntrl:]:?*\"\<\>\|]*) return 1 ;; esac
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
	fX9ps1Git_IsLocalPath "${text}" || return 1
	printf -v "${1}" '%s' "${text}"
}

## Goes to the top of the work tree, and makes that the work tree whatever core.worktree says. Runs in the $( ) that git then takes over, so none of it stays in the shell.
## 'git status' goes to core.worktree before it reads the config, and 'git config' doesn't. An include can depend on the folder, so without this, one could see a command that the other didn't. It can depend on the environment too, so both get the same one.
## With anything in $1, it prints the folder git should take for the repository.
function fX9ps1Git_GoToTop() {
	local last=""  line=""  gitDir=""  common=""  || return 1
	## Only 'git config' heeds GIT_CONFIG. The next 2 keep a partial clone from fetching what it lacks, with a command its config can name.
	## The trace shows which repository git took. The C locale keeps it in English. In any other one, a Mac's git leaves a filter out of the list when its name isn't valid text, and runs it anyway.
	unset GIT_CONFIG GIT_TRACE GIT_TRACE2 && export GIT_NO_LAZY_FETCH=1 GIT_ALLOW_PROTOCOL=none GIT_TRACE_SETUP=1 LC_ALL=C || return 1
	if [[ -n "${GIT_DIR:-}" ]]; then
		case "${GIT_DIR}" in /*|[A-Za-z]:*) ;; *) GIT_DIR="${PWD}/${GIT_DIR}" ;; esac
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
	## A bare repository doesn't have files to show, but a work tree added to one does.
	if ((isBare)); then
		if [[ -f .git ]]; then IFS= read -r line < .git || true; fi
		if [[ "${line}" != *[/\\]worktrees[/\\]* ]]; then return 1; fi
	fi
	export GIT_WORK_TREE="${PWD}"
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
	if [[ -z "${1:-}" ]]; then return 0; fi
	case "${gitDir}" in [/\\]*|[A-Za-z]:*) ;; *) gitDir="${PWD}/${gitDir}" ;; esac
	printf '%s\n' "${gitDir//$'\n'/?}"
}

## Fills the caller's gitConfig with the settings the prompt reads, and gitArgs with options that keep 'git status' from running
## any command the repository's own config names. Fails if there's one that can't be turned off.
function fX9ps1Git_ReadConfig() {
	local keys='^(filter\.|include|lfs\.(storage$|extension\.)|core\.bare$|branch\..*\.remote$|remote\..*\.url$)'  tab=$'\t'  nl=$'\n'  line=""  scope=""  name=""  var=""  wantDir=""  || return 1
	local plain="abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789._/+-"  || return 1
	local -i status=0  hasLfs=0  skipLfs=0  gotAll=0  || return 1
	gitArgs=(--no-optional-locks -c core.fsmonitor=false -c status.renames=false)  ## A search for renames can read files a partial clone doesn't have.
	if [[ -z "${__x9ps1Git_NoScopes:-}" ]]; then
		gitConfig="$(fX9ps1Git_GoToTop say || exit 128; exec git config --show-scope --get-regexp "${keys}" 2>&1)" || status=$?
		if ((status == 129)); then __x9ps1Git_NoScopes=1; fi
	fi
	## Git before 2.26 can't say whose setting it is, so there every filter counts as the repository's.
	if [[ -n "${__x9ps1Git_NoScopes:-}" ]]; then
		status=0
		gitConfig="$(fX9ps1Git_GoToTop say || exit 128; exec git config --get-regexp "${keys}" 2>&1)" || status=$?
	fi
	if ((status > 1)); then return 1; fi
	## Git goes up to a parent repository when it doesn't accept this one, and the parent wasn't checked. So the first line is the folder it should have taken, and the trace has the one it took.
	wantDir="${gitConfig%%"${nl}"*}"
	gitConfig="${gitConfig#*"${nl}"}"
	line="${gitConfig#*" setup: git_dir: "}"
	line="${line%%"${nl}"*}"
	if [[ "${line}" == ".git" ]]; then [[ "${wantDir}" == */.git ]] || return 1
	else                               [[ "${line}" -ef "${wantDir}" ]] || return 1
	fi
	## The settings start after the trace
	gitConfig="${gitConfig#*" setup: prefix: "}"
	case "${gitConfig}" in *"${nl}"*) gitConfig="${gitConfig#*"${nl}"}" ;; *) gitConfig="" ;; esac
	case "${gitConfig}" in *filter.*|*lfs.*|*include*|*"core.bare "[!f]*|*core.bare|*"core.bare${nl}"*) ;; *) return 0 ;; esac
	## Each setting starts a line, whatever its value has in it. A line that doesn't start as one of the settings asked for means no git part.
	## With no room for a temp file, bash skips the loop and goes on. So a last line is added here, and the loop has to get to it, with nothing after it.
	while IFS= read -r line; do
		if ((gotAll)); then return 1; fi
		scope=""
		case "${line}" in
			"end")        gotAll=1; continue ;;
			"warning: "*)  continue ;;  ## Such as for a global config it can't open. No setting starts like that.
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
			"include.path "*|includeif.*".path "*)
				case "${scope}" in system|global|command) continue ;; esac
				## A condition can have '.path ' in it too, so everything after the first one gets checked.
				fX9ps1Git_IsLocalPath "${line#*.path }" || return 1 ;;
			core.bare|"core.bare "*)
				case "${scope}" in system|global|command) continue ;; esac
				case "${line#core.bare }" in [Ff]alse|FALSE|[Nn]o|NO|[Oo]ff|OFF|0|"") ;; *) isBare=1 ;; esac ;;
			branch.*".remote "*|remote.*".url "*)  ;;
			*)  return 1 ;;
		esac
	done <<< "${gitConfig}${nl}end"
	if ((! gotAll)); then return 1; fi
	## Git LFS runs any extension the config names, so it gets its standard commands and doesn't see the config. Then it can't know of an extension or a storage folder set up on purpose either, and would store a second copy of the file, so it's turned off for those.
	if ((skipLfs)); then
		gitArgs+=(-c filter.lfs.clean= -c filter.lfs.process= -c filter.lfs.required=false)
	elif ((hasLfs)); then
		gitArgs+=(-c "filter.lfs.clean=GIT_CONFIG=/dev/null git-lfs clean -- %f" -c "filter.lfs.process=GIT_CONFIG=/dev/null git-lfs filter-process" -c filter.lfs.required=false)
	fi
	return 0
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

	## Early exit if user overrides with "standard prompt" environment variable
	if [[ "${X9PS1_STANDARD:-}" == "1" ]]; then
		## Standard Debian-style prompt. tput is a process, so a sourced copy asks it once.
		if [[ -z "${__x9ps1Git_HasColor:-}" ]]; then
			__x9ps1Git_HasColor=0
			if [[ -x /usr/bin/tput ]] && tput setaf 1 >&/dev/null; then __x9ps1Git_HasColor=1; fi
		fi
		if [[ "${__x9ps1Git_HasColor}" == "1" ]]; then
			printf -v "${1}" '%s' "${debian_chroot:+(${debian_chroot})}\[\033[01;32m\]\u@\h\[\033[00m\]:\[\033[01;34m\]\w\[\033[00m\]\$ "
		else
			printf -v "${1}" '%s' "${debian_chroot:+(${debian_chroot})}\u@\h:\w\$ "
		fi
		return 0
	fi

	## Quick options
	local -ri addArrowToEnd=1
	local -ri addNewlineToEnd=0

	## PS1 elements
	local -r UserName="\u"
	local -r HostName="\h"
	local -r WorkingDir="\w"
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

	## Only file tests until a .git turns up, then git itself, twice. The 'exec' makes git take
	## the place of the $( )'s subshell, which bash 3.2 and any redirect would otherwise keep.
	if fX9ps1Git_MaybeInRepo && command -v git >/dev/null 2>&1; then

		## One call answers the branch, whether it's committed, and where it stands against its upstream.
		## The porcelain form is the same in every language, where the plain status text is translated.
		local gitStatus=""  gitConfig=""
		local -a gitArgs=()
		local -i isBare=0
		## A submodule has a config of its own, so git doesn't look inside for edits.
		if fX9ps1Git_ReadConfig; then
			gitStatus="$(fX9ps1Git_GoToTop && exec git "${gitArgs[@]}" status --porcelain=v2 --branch --ignore-submodules=dirty 2>/dev/null)" || true
		fi
		if [[ -n "${gitStatus}" ]]; then

			## Header lines all start with '#' and come first. Any other line is a change.
			local -r nl=$'\n'
			local gitBranch=""  gitAheadBehind=""  gitAhead=""  gitBehind=""  safeText=""
			local -i isCommitted=1  isInSyncWithUpstream=0
			if [[ "${nl}${gitStatus}" == *"${nl}"[!#]* ]]; then isCommitted=0; fi
			if [[ "${nl}${gitStatus}" == *"${nl}# branch.head "* ]]; then
				gitBranch="${gitStatus#*"# branch.head "}"
				gitBranch="${gitBranch%%"${nl}"*}"
			fi

			## No 'branch.ab' line means no upstream, so there's nothing to be level with.
			if [[ "${nl}${gitStatus}" == *"${nl}# branch.ab +"* ]]; then
				gitAheadBehind="${gitStatus#*"# branch.ab +"}"
				gitAheadBehind="${gitAheadBehind%%"${nl}"*}"
				gitAhead="${gitAheadBehind%% *}"
				gitBehind="${gitAheadBehind##*-}"
			fi
			if [[ -n "${gitAhead}" && "${gitAhead}" != *[!0-9]* && -n "${gitBehind}" && "${gitBehind}" != *[!0-9]* ]]; then
				gitAhead=$((10#${gitAhead}))
				gitBehind=$((10#${gitBehind}))
				isInSyncWithUpstream=$((gitAhead == 0 && gitBehind == 0))
			else
				gitAhead=0
				gitBehind=0
			fi

			## The remote the branch tracks, else origin, else the first one by name, as 'git remote'
			## lists them. None is fine too.
			local gitRemote=""  gitRepo=""  line=""  name=""
			if [[ "${gitBranch}" != "(detached)" ]]; then
				fX9ps1Git_ConfigValue gitRemote "branch.${gitBranch}.remote" "${gitConfig}"
			fi
			if [[ -z "${gitRemote}" || "${gitRemote}" == "." ]]; then
				gitRemote=""
				if [[ "${nl}${gitConfig}" == *[$'\t\n']"remote.origin.url "* ]]; then
					gitRemote="origin"
				else
					while IFS= read -r line; do
						name="${line%% *}"
						name="${name#*$'\t'}"
						[[ "${name}" == remote.*.url ]] || continue
						name="${name#remote.}"
						name="${name%.url}"
						if [[ -z "${gitRemote}" || "${name}" < "${gitRemote}" ]]; then gitRemote="${name}"; fi
					done <<< "${gitConfig}"
				fi
			fi
			if [[ -n "${gitRemote}" ]]; then
				fX9ps1Git_ConfigValue gitRepo "remote.${gitRemote}.url" "${gitConfig}"
				gitRepo="${gitRepo#*@}"  ## An ssh remote starts with 'git@' on every line, so it says nothing.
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
