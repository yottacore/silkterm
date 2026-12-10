#!/usr/bin/env bash

##	- Purpose:
##		The release notes' download table first, under `## Downloads`, and the changelog section last, under `## Changes`: OS and Linux flavor in rows, architecture in columns, each cell linking only the files that are uploaded, under the names GitHub gives them.
##	- Test ID: ddgbk
##	- History: At bottom of file.

##	Copyright © 2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]
##	SPDX-License-Identifier: MIT

set -euo pipefail
meDir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "${meDir}/../.." && pwd)"
# shellcheck source=cicd/utility/release-notes.bash
source "${root}/utility/release-notes.bash"

failures=0
fCheck(){ local -r what="${1}"; shift; if "${@}"; then echo "  ok   ${what}"; else echo "  FAIL ${what}"; failures=$((failures + 1)); fi; }

slug="someone/silkterm"
tag="v1.2.3-beta4"
base="https://github.com/${slug}/releases/download/${tag}"
pre="silkterm-1.2.3-beta4-"
all=(
	"${pre}linux-arm64" "${pre}linux-arm64.deb" "${pre}linux-arm64.rpm"
	"${pre}linux-x86_64" "${pre}linux-x86_64.deb" "${pre}linux-x86_64.rpm"
	"${pre}sha256sums.txt"
	"${pre}windows-arm64-setup.exe" "${pre}windows-arm64.exe"
	"${pre}windows-x86_64-setup.exe" "${pre}windows-x86_64.exe"
)

notes=""
fNotes(){ notes="$(fReleaseNotes "${slug}" "${tag}" silkterm 1.2.3-beta4 "${@}")"; }
fHas(){ [[ "${notes}" == *"${1}"* ]]; }
fLacks(){ [[ "${notes}" != *"${1}"* ]]; }
## One table cell: row by its first column, column 1 for x86_64, 2 for ARM64.
fCell(){
	local line
	line="$(grep -F -- "| ${1} " <<< "${notes}" || true)"
	local -a cells
	IFS='|' read -r -a cells <<< "${line}"
	local value="${cells[$(( ${2} + 1 ))]:-}"
	value="${value#"${value%%[! ]*}"}"; printf '%s' "${value%"${value##*[! ]}"}"
}
fCellIs(){ [[ "$(fCell "${1}" "${2}")" == "${3}" ]]; }
fTableRows(){ grep -c '^| ' <<< "${notes}" || true; }
fRowsAre(){ [[ "$(fTableRows)" == "${1}" ]]; }
## A table line with its padding squeezed to one space.
fLineIs(){ [[ "$(grep -F -- "| ${1} " <<< "${notes}" | tr -s ' ')" == "${2}" ]]; }
fRowOrderIs(){ [[ "$(grep '^| ' <<< "${notes}" | cut -d'|' -f2 | sed 's/ *$//; s/^ //' | paste -sd ',')" == "${1}" ]]; }
fNoTrailingPipe(){ ! grep -q '|[[:space:]]*$' <<< "${notes}"; }
fTableFirst(){ [[ "${notes}" == $'## Downloads\n\n| OS '* ]]; }
fNotesEnd(){ [[ "${notes}" == *"${1}" ]]; }

rows="OS,:---,Windows,Linux - Debian/Ubuntu,Linux - Red Hat/Fedora,Linux - any"
deb="Linux - Debian/Ubuntu"; rpm="Linux - Red Hat/Fedora"; any="Linux - any"

## Paths, as release.bash passes them; only the name may reach a link.
fNotes "Bxyz" "${all[@]/#//some/dir/}"
echo "full set:"
fCheck "header has OS, then x86_64, then ARM64" fLineIs OS "| OS | x86_64 | ARM64"
fCheck "delimiter row is :---" fLineIs :--- "| :--- | :--- | :---"
fCheck "rows: Windows, then each Linux flavor" fRowOrderIs "${rows}"
fCheck "the table is first, under its heading" fTableFirst
fCheck "only one Downloads heading" test "$(grep -c '^## Downloads$' <<< "${notes}")" -eq 1
fCheck "the README line ends it without a changelog" fNotesEnd $'says which one you are running.\n\nSee the README for details.'
fCheck "no trailing pipes" fNoTrailingPipe
fCheck "Windows x86_64 cell: installer, then portable" fCellIs Windows 1 \
	"[Installer](${base}/${pre}windows-x86_64-setup.exe), [Portable](${base}/${pre}windows-x86_64.exe)"
fCheck "Windows ARM64 cell" fCellIs Windows 2 \
	"[Installer](${base}/${pre}windows-arm64-setup.exe), [Portable](${base}/${pre}windows-arm64.exe)"
fCheck "no macOS anywhere" fLacks "macOS"
fCheck "Debian x86_64 cell" fCellIs "${deb}" 1 "[.deb](${base}/${pre}linux-x86_64.deb)"
fCheck "Debian ARM64 cell" fCellIs "${deb}" 2 "[.deb](${base}/${pre}linux-arm64.deb)"
fCheck "Red Hat x86_64 cell" fCellIs "${rpm}" 1 "[.rpm](${base}/${pre}linux-x86_64.rpm)"
fCheck "Red Hat ARM64 cell" fCellIs "${rpm}" 2 "[.rpm](${base}/${pre}linux-arm64.rpm)"
fCheck "any Linux x86_64 cell" fCellIs "${any}" 1 "[Binary](${base}/${pre}linux-x86_64)"
fCheck "any Linux ARM64 cell" fCellIs "${any}" 2 "[Binary](${base}/${pre}linux-arm64)"
fCheck "no directory leaks into a link" fLacks "/some/dir"
fCheck "checksums on a line of their own" fHas $'\n\nSHA-256 checksums: ['"${pre}sha256sums.txt](${base}/${pre}sha256sums.txt)"$'\n'
fCheck "checksums not in the table" fLacks "sha256sums.txt) |"
fCheck "build line kept" fHas $'\n\nBuild Bxyz. Every download here is that build; `silkterm --version` says'
fCheck "README line kept" fHas "See the README for details."
fCheck "nothing else listed" fLacks "Other downloads"

## Missing assets: a cell keeps what is there, and an empty one is marked.
some=()
for name in "${all[@]}"; do
	case "${name}" in *linux-arm64.rpm|*windows-arm64*) ;; *) some+=("${name}") ;; esac
done
fNotes "" "${some[@]}"
echo "missing assets:"
fCheck "no link to the missing .rpm" fLacks "linux-arm64.rpm"
fCheck "its cell is marked" fCellIs "${rpm}" 2 "Not available"
fCheck "the other ARM64 Linux cells keep theirs" fCellIs "${deb}" 2 "[.deb](${base}/${pre}linux-arm64.deb)"
fCheck "an empty Windows cell is marked" fCellIs Windows 2 "Not available"
fCheck "no link to the missing Windows ARM64 files" fLacks "windows-arm64"
fCheck "the other cells are untouched" fCellIs Windows 1 \
	"[Installer](${base}/${pre}windows-x86_64-setup.exe), [Portable](${base}/${pre}windows-x86_64.exe)"
fCheck "no build line without a build number" fLacks "Every download here"
fCheck "the table is still first" fTableFirst

## Nothing uploaded but the checksums.
fNotes "" "${pre}sha256sums.txt"
echo "nothing built:"
fCheck "every cell is marked" fCellIs "${any}" 1 "Not available"
fCheck "and every row is still there" fRowOrderIs "${rows}"
fCheck "no download links at all" fLacks "${pre}linux"

## A file given as a URL is linked there, and a caller can add a row with its own files.
other="https://github.com/someone/other/releases/download/${tag}"
saveRows=("${releaseNotesRows[@]}"); saveSlots=("${releaseNotesSlots[@]}")
releaseNotesRows=("${releaseNotesRows[0]}" "extra|Extra" "${releaseNotesRows[@]:1}")
releaseNotesSlots+=("extra|x86_64|extra-x86_64|Binary" "extra|arm64|extra-arm64|Binary")
fNotes "" "${all[@]/#/${base}/}" "${pre}extra-x86_64" "${other}/${pre}extra-x86_64.txt"
releaseNotesRows=("${saveRows[@]}"); releaseNotesSlots=("${saveSlots[@]}")
echo "links elsewhere, and an added row:"
fCheck "a URL is linked as given" fCellIs Windows 1 \
	"[Installer](${base}/${pre}windows-x86_64-setup.exe), [Portable](${base}/${pre}windows-x86_64.exe)"
fCheck "so are the checksums" fHas "SHA-256 checksums: [${pre}sha256sums.txt](${base}/${pre}sha256sums.txt)"
fCheck "the added row goes where the caller put it" fRowOrderIs "OS,:---,Windows,Extra,Linux - Debian/Ubuntu,Linux - Red Hat/Fedora,Linux - any"
fCheck "its file links under this release" fCellIs Extra 1 "[Binary](${base}/${pre}extra-x86_64)"
fCheck "and its empty cell is marked" fCellIs Extra 2 "Not available"
fCheck "an unplaced URL keeps its own address" fHas "Other downloads: [${pre}extra-x86_64.txt](${other}/${pre}extra-x86_64.txt)"
fNotes "" "${all[@]}"
fCheck "the rows are back after" fRowOrderIs "${rows}"

## The signature goes with the checksums, and a file the table has no place for
## is still linked rather than dropped.
fNotes "" "${all[@]}" "${pre}sha256sums.txt.sig" "${pre}macos-universal.tar.gz"
echo "extra files:"
fCheck "signature beside the checksums" fHas "${pre}sha256sums.txt), signed: [${pre}sha256sums.txt.sig](${base}/${pre}sha256sums.txt.sig)"
fCheck "an unplaced file is listed under other downloads" fHas "Other downloads: [${pre}macos-universal.tar.gz](${base}/${pre}macos-universal.tar.gz)"
fCheck "and is not a table row" fRowOrderIs "${rows}"

## GitHub renames a '~' (Debian-style pre-release) to '.', and the link must use
## the name it ends up with.
notes="$(fReleaseNotes "${slug}" v1.0.0-alpha.1 silkterm '1.0.0~alpha.1' "" 'silkterm-1.0.0~alpha.1-linux-x86_64')"
echo "renamed asset:"
fCheck "link uses GitHub's name" fCellIs "${any}" 1 "[Binary](https://github.com/${slug}/releases/download/v1.0.0-alpha.1/silkterm-1.0.0.alpha.1-linux-x86_64)"
fCheck "no '~' in any link" fLacks "~"

## The version's changelog section goes last, and no other.
cl=$'# Changelog\n\n<!--\n## vNEXT - DATE\n\n### Added\n-->\n\n## v1.2.3-beta4 - 2026-11-26\n\n### Added\n\n- A minimap.\n\n- Tabs name themselves.\n\n## v1.2.3-beta3 - 2026-08-23\n\n### Notes\n\n- Older.\n'
fChangesAre(){ [[ "$(fReleaseNotes_Changes "${1}" <<< "${cl}")" == "${2}" ]]; }
echo "changelog section:"
fCheck "the version's section, without its heading" fChangesAre 1.2.3-beta4 $'### Added\n\n- A minimap.\n\n- Tabs name themselves.'
fCheck "an older version gets its own" fChangesAre 1.2.3-beta3 $'### Notes\n\n- Older.'
fCheck "a version that only starts the same gets nothing" fChangesAre 1.2.3-beta ""
fCheck "a version with no section gets nothing" fChangesAre 9.9.9 ""
notes="$(RELEASE_CHANGELOG=<(printf '%s' "${cl}") fReleaseNotes "${slug}" "${tag}" silkterm 1.2.3-beta4 "" "${all[@]}")"
fCheck "the notes end with it, under its heading" fNotesEnd $'See the README for details.\n\n## Changes\n\n### Added\n\n- A minimap.\n\n- Tabs name themselves.'
fCheck "and leave the rest out" fLacks "Older."
fCheck "the table is still first" fTableFirst
notes="$(RELEASE_CHANGELOG=/nonexistent/changelog.md fReleaseNotes "${slug}" "${tag}" silkterm 1.2.3-beta4 "" "${all[@]}")"
fCheck "no changelog, no section" fNotesEnd $'sha256sums.txt)\n\nSee the README for details.'
fCheck "and no Changes heading" fLacks "## Changes"
fCheck "the table is still first" fTableFirst

echo "owner/repo from the remote:"
fSlugIs(){ [[ "$(fReleaseNotes_RepoSlug "${1}" 2>/dev/null || true)" == "${2}" ]]; }
fCheck "ssh alias" fSlugIs "github_jim-collier:yottacore/silkterm.git" "yottacore/silkterm"
fCheck "scp form" fSlugIs "git@github.com:yottacore/silkterm.git" "yottacore/silkterm"
fCheck "https" fSlugIs "https://github.com/yottacore/silkterm.git" "yottacore/silkterm"
fCheck "https, no .git, trailing slash" fSlugIs "https://github.com/yottacore/silkterm/" "yottacore/silkterm"
fCheck "ssh url" fSlugIs "ssh://git@github.com/yottacore/silkterm.git" "yottacore/silkterm"
fCheck "a bare name is refused" fSlugIs "silkterm" ""

if ((failures)); then echo "${failures} failed"; exit 1; fi
echo "all passed"

##	History:
##		- 20261004 JC: Created.
##		- 20261126 JC: The changelog section.
##		- 20261208 JC: Table last, with the Linux flavors. URL files, and rows a caller adds.
##		- 20261209 JC: Table first, under `## Downloads`, and the changelog last, under `## Changes`.
