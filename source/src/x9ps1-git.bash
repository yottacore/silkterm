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
## Values come back through the variable named in $1, since a $( ) would cost a process.
function fX9ps1Git_PromptSafe() {
	local val="${2//[[:cntrl:]]/}"
	val="${val//\\/\\\\}"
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

## The value of key $2 in $3, which is 'git config --get-regexp' output.
function fX9ps1Git_ConfigValue() {
	local -r nl=$'\n'
	local val="${nl}${3}"
	if [[ "${val}" == *"${nl}${2} "* ]]; then
		val="${val#*"${nl}${2} "}"
		val="${val%%"${nl}"*}"
	else
		val=""
	fi
	printf -v "${1}" '%s' "${val}"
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

	## The powerline host block uses the host's color above as its background. White is the default there, so it's blue here.
	local hostBg="${colorHostname//[!0-9;]/}"
	if [[ "${hostBg}" == *"38;5;"* ]]; then
		hostBg="48;5;${hostBg##*;}"
	else
		hostBg="${hostBg##*;}"
		if [[ -z "${hostBg}" || "${hostBg}" == "37" ]]; then hostBg=34; fi
		hostBg=$((hostBg + 10))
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
	local blockRepo=""  blockBranch=""  blockBranchBg=""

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
		local gitStatus=""
		## A downloaded repository can name a command in core.fsmonitor, which a plain status would run.
		gitStatus="$(exec git --no-optional-locks -c core.fsmonitor=false status --porcelain=v2 --branch 2>/dev/null)" || true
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
			## lists them. None is fine too. One call reads every answer.
			local gitConfig=""  gitRemote=""  gitRepo=""  line=""  name=""
			gitConfig="$(exec git config --get-regexp '^(branch\..*\.remote|remote\..*\.url)$' 2>/dev/null)" || true
			if [[ "${gitBranch}" != "(detached)" ]]; then
				fX9ps1Git_ConfigValue gitRemote "branch.${gitBranch}.remote" "${gitConfig}"
			fi
			if [[ -z "${gitRemote}" || "${gitRemote}" == "." ]]; then
				gitRemote=""
				if [[ "${nl}${gitConfig}" == *"${nl}remote.origin.url "* ]]; then
					gitRemote="origin"
				else
					while IFS= read -r line; do
						[[ "${line}" == remote.*.url\ * ]] || continue
						name="${line%% *}"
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
			if ((isCommitted));          then blockBranch="${blockBranch}${unicodeCheckmark}"; blockBranchBg=42
			else                              blockBranch="${blockBranch}${unicodeXmark}";     blockBranchBg=41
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
		## Black text on the light backgrounds, and bright white on the dark ones. The path's soft blue is a fixed color, since a theme's own blue can be too light for the text. A 256-color host is taken to be a light one.
		local -r onDark=97  onLight=30
		local blocks=""  blockBg=""  hostText="${onDark}"  branchText="${onDark}"
		case "${hostBg}" in 42|43|46|47|10[1-7]|"48;5;"*) hostText="${onLight}" ;; esac
		if [[ "${blockBranchBg}" == "42" ]]; then branchText="${onLight}"; fi
		fX9ps1Git_AddBlock blocks blockBg 100         "${onDark}"  "${Time24}"
		fX9ps1Git_AddBlock blocks blockBg "${hostBg}" "${hostText}"  "${UserName}@${HostName}"
		fX9ps1Git_AddBlock blocks blockBg "48;2;64;98;146" "${onDark}"  "${WorkingDir}"
		if [[ -n "${blockRepo}"   ]]; then fX9ps1Git_AddBlock blocks blockBg 45 "${onDark}" "${blockRepo}"; fi
		if [[ -n "${blockBranch}" ]]; then fX9ps1Git_AddBlock blocks blockBg "${blockBranchBg}" "${branchText}" "${blockBranch}"; fi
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
##		- 20261222 JC: Added the powerline style, used when a font has the arrow or X9PS1_STYLE=powerline. A repository's core.fsmonitor command isn't run any more. Hosts can have a 256-color color.
