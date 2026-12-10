#!/usr/bin/env bash

##	Purpose:
##		- The release notes. The downloads table goes first, under `## Downloads`, with OS and Linux flavor in rows and CPU architecture in columns. The version's changelog section goes last, under `## Changes`.
##		- The table is built from the files being uploaded, so a build that is missing leaves its cell marked rather than a dead link.
##		- Sourced by release.bash. No network and no gh, so a test can run it on made-up file names.
##	History: At bottom of file.

##	Copyright © 2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]
##	Licensed under The MIT License (MIT). Full text at:
##		https://mit-license.org/
##	SPDX-License-Identifier: MIT

## GitHub turns any character outside [A-Za-z0-9._-] in an uploaded asset name
## into '.', so a link has to use the name as it ends up there.
fReleaseNotes_AssetName(){ local name="${1}"; printf '%s' "${name//[^A-Za-z0-9._-]/.}"; }

## fReleaseNotes_RepoSlug <remote url>
## owner/repo from a remote such as https://github.com/o/r.git, git@github.com:o/r,
## or an ssh alias like host_alias:o/r.git.
fReleaseNotes_RepoSlug(){
	local url="${1%/}"; url="${url%.git}"
	local -r repo="${url##*[/:]}"
	url="${url%[/:]*}"
	local -r owner="${url##*[/:]}"
	if [[ -z "${owner}" || -z "${repo}" || "${owner}" == "${url}" ]]; then
		echo "can't read owner/repo from remote '${1}'" >&2; return 1
	fi
	printf '%s/%s' "${owner}" "${repo}"
}

## fReleaseNotes_Changes <version> < changelog.md
## That version's section of the changelog, without its heading or the blank
## lines around it. Nothing when it has none.
fReleaseNotes_Changes(){
	local -r want="## v${1}"
	awk -v want="${want}" '
		$0 == want || index($0, want " ") == 1 { on = 1; next }
		on && /^## / { exit }
		on { lines[++n] = $0 }
		END {
			first = 1; while (first <= n && lines[first] ~ /^[[:space:]]*$/) first++
			last = n; while (last >= first && lines[last] ~ /^[[:space:]]*$/) last--
			for (i = first; i <= last; i++) print lines[i]
		}'
}

## The downloads table's rows, "key|name" from the top. A caller can change these, and the slots below, after sourcing this file.
releaseNotesRows=("windows|Windows" "deb|Linux - Debian/Ubuntu" "rpm|Linux - Red Hat/Fedora" "linux|Linux - any")
## "row|arch|file|label" in the order a cell lists them. File is the name after the prefix, and arch is the column.
releaseNotesSlots=(
	"windows|x86_64|windows-x86_64-setup.exe|Installer" "windows|x86_64|windows-x86_64.exe|Portable"
	"windows|arm64|windows-arm64-setup.exe|Installer"   "windows|arm64|windows-arm64.exe|Portable"
	"deb|x86_64|linux-x86_64.deb|.deb"                  "deb|arm64|linux-arm64.deb|.deb"
	"rpm|x86_64|linux-x86_64.rpm|.rpm"                  "rpm|arm64|linux-arm64.rpm|.rpm"
	"linux|x86_64|linux-x86_64|Binary"                  "linux|arm64|linux-arm64|Binary"
)

## fReleaseNotes <owner/repo> <tag> <exe name> <version> <build id or ""> <file>...
## Prints the notes. A file is a path or a bare name, linked under this release by its name. A file given as an https URL is linked as it is, for a file another release has.
## RELEASE_CHANGELOG names the changelog, whose section for the version goes last.
fReleaseNotes(){
	local -r slug="${1}" tag="${2}" exeName="${3}" version="${4}" buildId="${5}"
	shift 5
	local -r base="https://github.com/${slug}/releases/download/${tag}"
	local prefix="${exeName}-${version}-"
	prefix="${prefix//[^A-Za-z0-9._-]/.}"

	## Name to link.
	local -A uploaded=() used=()
	local -a order=()
	local file name
	for file in "${@}"; do
		name="${file##*/}"; name="${name//[^A-Za-z0-9._-]/.}"
		[[ -n "${uploaded[${name}]:-}" ]] && continue
		if [[ "${file}" == https://* ]]; then uploaded[${name}]="${file}"; else uploaded[${name}]="${base}/${name}"; fi
		order+=("${name}")
	done

	local -A cell=()
	local slot row arch label key
	for slot in "${releaseNotesSlots[@]}"; do
		IFS='|' read -r row arch file label <<< "${slot}"
		name="${prefix}${file}"
		[[ -n "${uploaded[${name}]:-}" ]] || continue
		used[${name}]=1
		key="${row}|${arch}"
		cell[${key}]+="${cell[${key}]:+, }[${label}](${uploaded[${name}]})"
	done

	local -a rowNames=("OS" ":---") rowKeys=("" "")
	for row in "${releaseNotesRows[@]}"; do rowKeys+=("${row%%|*}"); rowNames+=("${row#*|}"); done
	local -ra colHeads=("x86_64" "ARM64")
	local -ra colKeys=("x86_64" "arm64")
	local -a grid=()
	local col value
	for row in "${!rowNames[@]}"; do
		grid+=("${rowNames[row]}")
		for col in "${!colKeys[@]}"; do
			case "${row}" in
				0) value="${colHeads[col]}" ;;
				1) value=":---" ;;
				*) value="${cell[${rowKeys[row]}|${colKeys[col]}]:-Not available}" ;;
			esac
			grid+=("${value}")
		done
	done

	## Pad every column but the last, which has no trailing pipe to line up.
	local -r cols=$(( ${#colKeys[@]} + 1 ))
	local -a width=()
	local i
	for i in "${!grid[@]}"; do
		col=$(( i % cols ))
		if (( ${#grid[i]} > ${width[col]:-0} )); then width[col]=${#grid[i]}; fi
	done

	## The table goes first, under its own heading, so a reader finds the downloads without scrolling past the changes.
	printf '%s\n\n' "## Downloads"
	local line=""
	for i in "${!grid[@]}"; do
		col=$(( i % cols ))
		if (( col == cols - 1 )); then
			printf '%s| %s\n' "${line}" "${grid[i]}"; line=""
		else
			printf -v line '%s| %-*s ' "${line}" "${width[col]}" "${grid[i]}"
		fi
	done

	local -r sums="${prefix}sha256sums.txt"
	local others=""
	for name in "${order[@]}"; do
		[[ -n "${used[${name}]:-}" || "${name}" == "${sums}" || "${name}" == "${sums}.sig" ]] && continue
		others+="${others:+, }[${name}](${uploaded[${name}]})"
	done
	[[ -z "${others}" ]] || printf '\nOther downloads: %s\n' "${others}"

	if [[ -n "${uploaded[${sums}]:-}" ]]; then
		printf '\nSHA-256 checksums: [%s](%s)' "${sums}" "${uploaded[${sums}]}"
		[[ -z "${uploaded[${sums}.sig]:-}" ]] || printf ', signed: [%s.sig](%s)' "${sums}" "${uploaded[${sums}.sig]}"
		printf '\n'
	fi

	if [[ -n "${buildId}" ]]; then
		printf '\nBuild %s. Every download here is that build; %s says which one you are running.\n' "${buildId}" "\`${exeName} --version\`"
	fi
	printf '\n%s\n' "See the README for details."

	## The changelog's own ### sections would otherwise read as part of Downloads.
	local changes=""
	if [[ -n "${RELEASE_CHANGELOG:-}" && -r "${RELEASE_CHANGELOG}" ]]; then
		changes="$(fReleaseNotes_Changes "${version}" < "${RELEASE_CHANGELOG}")"
	fi
	[[ -z "${changes}" ]] || printf '\n%s\n\n%s\n' "## Changes" "${changes}"
}

##	History:
##		- 20261004 JC: Created.
##		- 20261126 JC: The version's changelog section goes first.
##		- 20261208 JC: Table goes last, with a row per Linux flavor. A file can be a URL, and a caller can add rows.
##		- 20261209 JC: Table goes first, under `## Downloads`, and the changelog section last, under `## Changes`.
