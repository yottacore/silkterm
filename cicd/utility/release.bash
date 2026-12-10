#!/usr/bin/env bash

##	- Purpose: Cut a release locally from main. No hosted CI: the tag, the
##	  artifacts, and the optional GitHub Release upload all happen on this box.
##	- Flow (run after merging dev into main --no-ff):
##	   1. verify: on main, clean tree, version bumped, README badge matches
##	   2. run the full pipeline if the release artifacts are missing/stale
##	   3. tag the merge: v<version>, where <version> comes from source/Cargo.toml
##	      alone (the build stamps from it too, so they can never disagree)
##	   4. --push: push main + the tag
##	   5. --publish: also attach cicd/artifacts/release/* to a GitHub Release
##	      as plain uploads (gh CLI; no Actions)
##	   6. --publish, when the private repo is beside this one: its release follows.
##	      Its checks run before the tag, so one it would refuse stops this release
##	      too. It's skipped when that repo can't be written from here.
##	- Syntax:
##	  cicd/utility/release.bash [--push] [--publish] [-y]
##	  With no flags it tags only and prints the remaining steps.

##	Copyright (c) 2026 Bubbles
##	Licensed under The MIT License (MIT). Full text at:
##		https://mit-license.org/
##	SPDX-License-Identifier: MIT


set -Eeuo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "${here}/../.." && pwd)"
cd "${root}"
source "${here}/../config.bash"
source "${here}/include/remote-git.bash"
##  shellcheck source=cicd/utility/include/echo.bash
source "${here}/include/echo.bash"

doPush=0; doPublish=0; assumeYes=0
while (($#)); do case "${1}" in
	--push)    doPush=1; shift ;;
	--publish) doPush=1; doPublish=1; shift ;;
	-y|--yes)  assumeYes=1; shift ;;
	-h|--help) sed -n '/^##	- Purpose:/,/^##	Copyright/p' "${BASH_SOURCE[0]}" | sed '$d; s/^##	\{0,1\}//'; exit 0 ;;
	*) fEcho_Clean "unknown option: ${1} (try --help)" >&2; exit 2 ;;
esac; done

## 1. Preconditions: releases only cut from a clean main, with the version
## already bumped on dev (so no commit ever goes directly onto main here).
branch="$(git rev-parse --abbrev-ref HEAD)"
[[ "${branch}" == "main" ]] || fDie "not on main (on ${branch}); merge dev --no-ff into main first"
git diff --quiet && git diff --cached --quiet || fDie "working tree not clean"

ver="$(sed -n 's/^version *= *"\(.*\)".*/\1/p' "${VERSION_MANIFEST}" | head -1)"
[[ -n "${ver}" ]] || fDie "no version in ${VERSION_MANIFEST}"
tag="v${ver}"
git rev-parse -q --verify "refs/tags/${tag}" >/dev/null && fDie "tag ${tag} already exists - bump the version on dev first"

## The README release badge is static; it must be bumped on dev with the version
## (shields.io escapes '-' as '--'), never patched here on main.
badgeVer="${ver//-/--}"
grep -q "Release-${badgeVer}-" README.md || fDie "README release badge does not say ${ver} - update it on dev before the release merge"

## 2. Release artifacts must exist and have this version (full cicd run makes them).
artDir="${RELEASE_ARTIFACT_DIR}"
sums="${artDir}/${EXE_NAME}-${ver}-sha256sums.txt"
[[ -s "${sums}" ]] || fDie "no ${sums} - run cicd/cicd.bash --long, or a full run with --arm, first"
( cd "${artDir}" && sha256sum -c "${EXE_NAME}-${ver}-sha256sums.txt" >/dev/null ) || fDie "artifact checksums don't verify"
## The sums only say the artifacts match each other. This says they match the
## source being tagged - without it a pipeline run, more commits, then a merge
## leaves a stale artifact directory that verifies cleanly and publishes the old
## binaries under the new tag. It also says the set is whole, since a --quick or
## --no-cross run leaves the native binary in there on its own and reads exactly
## like a full one from here.
##  shellcheck source=cicd/utility/built-from.bash
source "$(dirname "${BASH_SOURCE[0]}")/built-from.bash"
why="$(fCheckBuiltFrom "${artDir}")" || fDie "${why}"
## A full run leaves the ARM64 builds out unless --long or --arm asks, and the note above knows only what that run built, so the ARM64 binaries are looked for by name.
## fMissingArm <dir> <version>: prints each ARM64 binary the config builds that isn't in <dir>.
fMissingArm(){
	local t rest osarch art name
	local -a targets=()
	declare -p CROSS_TARGETS &>/dev/null && targets=("${CROSS_TARGETS[@]}")
	for t in "${targets[@]}"; do
		rest="${t#*|}"; osarch="${rest%%|*}"; rest="${rest#*|}"; art="${rest%%|*}"
		[[ "${osarch}" == *arm64* ]] || continue
		name="${EXE_NAME}-${2}-${osarch}"; [[ "${art}" != *.exe ]] || name+=".exe"
		[[ -e "${1}/${name}" ]] || echo "${name}"
	done
}
missing="$(fMissingArm "${artDir}" "${ver}")"
[[ -z "${missing}" ]] || fDie "no ARM64 build here (${missing//$'\n'/, }) - run cicd/cicd.bash --long, or a full run with --arm, first"

## The build number comes out of the artifact itself. Every target in a pipeline
## run shares one (cicd pins SILK_BUILD_MINUTES), so the native binary's number is
## also the Windows and ARM ones. Asking the artifact rather than the clock is what
## stops the notes naming a build nobody can download.
native="${artDir}/${EXE_NAME}-${ver}-linux-$(uname -m)"
buildId=""
if [[ -x "${native}" ]]; then
	## || true: pipefail makes an artifact that won't run (wrong arch, missing lib)
	## fail the assignment, and set -e would take the whole release down with it.
	buildId="$("${native}" --version 2>/dev/null | sed -n 's/.* build \([^ ]*\)\( ([0-9-]*)\)\{0,1\}$/\1/p' || true)"
fi
[[ -n "${buildId}" ]] || fEcho_Clean "note: couldn't read a build number from ${native##*/}; notes will omit it"

## Sign the checksum file. Everything else is covered by it, so one signature
## covers the whole release. Done before the tag so a signing failure costs
## nothing.
sig="${sums}.sig"
rm -f "${sig}"
if [[ -n "${RELEASE_SIGN_KEY:-}" ]]; then
	[[ -r "${RELEASE_SIGN_KEY}" ]] || fDie "can't read the signing key ${RELEASE_SIGN_KEY}"
	command -v ssh-keygen >/dev/null 2>&1 || fDie "ssh-keygen not found, and the release is set up to be signed"
	ssh-keygen -Y sign -f "${RELEASE_SIGN_KEY}" -n "${RELEASE_SIGN_NAMESPACE}" "${sums}" >/dev/null \
		|| fDie "signing ${sums##*/} failed"
	[[ -s "${sig}" ]] || fDie "signing produced no ${sig##*/}"
	fEcho_Clean "signed ${sums##*/}"
else
	fEcho_Clean "note: no signing key set (RELEASE_SIGN_KEY) - this release will be unsigned"
fi

## The notes link each download by name, so they are built from the same list
## that gets uploaded, before the tag so a problem here costs nothing.
assets=("${artDir}/${EXE_NAME}-${ver}-"*)
notes=""; slug=""
if ((doPublish)); then
	##  shellcheck source=cicd/utility/release-notes.bash
	source "${here}/release-notes.bash"
	slug="$(fReleaseNotes_RepoSlug "$(git remote get-url origin)")" || fDie "no GitHub owner/repo for the download links"
	notes="$(RELEASE_CHANGELOG="${root}/changelog.md" fReleaseNotes "${slug}" "${tag}" "${EXE_NAME}" "${ver}" "${buildId}" "${assets[@]}")"
fi

## fPrivateCheck <private release.bash> <public root>: its dry run. Returns 0 when it would pass, 3 with its skip line when that repo can't be written from here, and 1 with why when it would fail.
fPrivateCheck(){
	local out rc=0
	out="$("${1}" --public "${2}" --dry-run 2>&1)" || rc=$?
	case "${rc}" in
		0) return 0 ;;
		3) echo "${out##*$'\n'}"; return 3 ;;
		*) echo "${out}"; return 1 ;;
	esac
}
## Like cicd.bash --long, this takes the private repo only when it's checked out beside this one. Its release links back to this one, so it goes second, but its checks go first: a Mac build it would refuse after this release was out left a tag that a rerun refuses.
privRelease=""; privSays="no"
if ((doPublish)); then
	privRelease="$(cd "${root}/../.." && pwd)/${PRIVATE_DIR}/repo/cicd/release.bash"
	if [[ -x "${privRelease}" ]]; then
		privRc=0; privWhy="$(fPrivateCheck "${privRelease}" "${root}")" || privRc=$?
		case "${privRc}" in
			0) privSays="yes, its checks pass" ;;
			3) privSays="skipped - ${privWhy#private release: }"; privRelease="" ;;
			*) fEcho_Clean "${privWhy}" >&2; fDie "the private release would fail, so nothing was tagged" ;;
		esac
	else
		privRelease=""
	fi
fi

fEcho_Clean
fEcho_Clean "Release ${tag} from $(git rev-parse --short HEAD) on main${buildId:+, build ${buildId}}"
fEcho_Clean "Artifacts:"; ls -1 "${artDir}/${EXE_NAME}-${ver}-"* | sed 's/^/  /'
fEcho_Clean "Push: ${doPush}  Publish (gh): ${doPublish}"
((! doPublish)) || fEcho_Clean "Private release: ${privSays}"
if ((! assumeYes)); then read -r -p "Proceed? [y/N] " a; [[ "${a}" == [yY]* ]] || exit 1; fi

## 3. Tag the merge.
git tag -a "${tag}" -m "${tag}"
fEcho_Clean "tagged ${tag}"

## 4/5. Push and publish.
if ((doPush)); then
	fRemoteGit push origin main
	fRemoteGit push origin "${tag}"
	fEcho_Clean "pushed main + ${tag}"
else
	fEcho_Clean "next: git push origin main && git push origin ${tag}"
fi
## A semver version with a pre-release suffix (the '-' in 1.0.0-beta2) is
## marked as one on the release page too. Both installers go by that mark, and a
## stable install takes a pre-release only when no full release exists. A beta
## published unmarked would become the stable release.
prerelease=()
if [[ "${ver}" == *-* ]]; then prerelease=(--prerelease); fi

if ((doPublish)); then
	command -v gh >/dev/null 2>&1 || fDie "gh CLI not found"
	fRemoteGh release create "${tag}" --repo "${slug}" --title "${APP_NAME} ${ver}" --notes "${notes}" \
		"${prerelease[@]}" "${assets[@]}"
	fEcho_Clean "GitHub Release ${tag} created with artifacts${prerelease:+ (pre-release)}"
	if [[ -n "${privRelease}" ]]; then
		privRc=0; "${privRelease}" --public "${root}" || privRc=$?
		((privRc == 0 || privRc == 3)) || fDie "the private release failed; ${tag} is published here, so rerun ${privRelease} --public ${root} once it's fixed"
	fi
elif ((doPush)); then
	fEcho_Clean "next (optional): gh release create ${tag} ${prerelease[*]} ${artDir}/${EXE_NAME}-${ver}-*"
fi

##	History:
##		- 20260711: Created.
##		- 20261006: Output through the shared fEcho and fDie helpers.
##		- 20261126: The notes start with the version's changelog section.
##		- 20261208: Refuses a release without the ARM64 binaries, which only --long or --arm builds.
##		- 20261208: --publish runs the private repo's release after this one, when it's beside this repo.
##		- 20261210: The private release's checks run before the tag, and a private repo that can't be written from here is skipped.
