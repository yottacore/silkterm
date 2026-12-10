#!/usr/bin/env bash

##	- Purpose:
##		A release may only publish artifacts built from the source being tagged.
##		The checksums only say the artifacts match each other, which let a stale
##		build go out under a new tag with everything reporting green.
##	- Test ID: dcbe0
##	- History: At bottom of file.

##	Copyright © 2026 Jim Collier [ID: 2უNაɘ«҂թȹɤξπ๙¿ձϖ]
##	SPDX-License-Identifier: GPL-2.0-or-later

set -euo pipefail
meDir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=cicd/tests/_testdir.bash
source "${meDir}/../_testdir.bash"; fTestDir_Use
root="$(cd "${meDir}/../.." && pwd)"
# shellcheck source=cicd/utility/built-from.bash
source "${root}/utility/built-from.bash"

failures=0
fCheck(){ local -r what="${1}"; shift; if "${@}"; then echo "  ok   ${what}"; else echo "  FAIL ${what}"; failures=$((failures + 1)); fi; }

work="$(mktemp -d)"
fEnd(){ local -r rc=$?; fTestDir_Rm "${work}" || true; fTestDir_End "${rc}"; }
trap fEnd EXIT
cd "${work}"
git init -q .
## The artifact directory is gitignored in the real tree, as it has to be now that
## an untracked file counts against the build.
printf 'art/\nignored/\n' > .gitignore
git -c user.name=t -c user.email=t@t add .gitignore
git -c user.name=t -c user.email=t@t commit -q -m first
mkdir art

fCommit(){ git -c user.name=t -c user.email=t@t commit -q "${@}"; }
fNot(){ ! fCheckBuiltFrom art >/dev/null; }
fYes(){ fCheckBuiltFrom art >/dev/null; }
fWhy(){ fCheckBuiltFrom art 2>&1 || true; }
fSays(){ [[ "$(fWhy)" == *"${1}"* ]]; }

fCheck "no note at all is refused" fNot

fWriteBuiltFrom art
fCheck "a note written here and now is accepted" fYes

## More commits, then the release is cut: the artifacts are now stale.
echo change > file.txt
git add file.txt
fCommit -m second
fCheck "a stale artifact directory is refused" fNot

## A merge keeps the tree, so a release cut from main after 'dev -> main --no-ff'
## still matches what the pipeline built on dev.
fWriteBuiltFrom art
git checkout -q -b rel
fCommit --allow-empty -m "merge (same tree)"
fCheck "the same tree on another branch is accepted" fYes

## A dirty tree at build time says nothing about what was built.
echo more >> file.txt
fWriteBuiltFrom art
fCheck "a build from a dirty tree is refused" fNot
git checkout -q -- file.txt

## A commit made in this tree while the builds run. The note used to be written
## from the tree as it was by then, so it named the new commit as clean while the
## binaries were built from the commit before it. A run long enough to cross-build
## can have one of each.
state="$(fSourceState)"
echo "second session" > other.txt
git add other.txt
fCommit -m "another session, mid-build"
fWriteBuiltFrom art "${state}"
fCheck "a commit made while the builds ran is refused" fNot
fCheck "and it says the source changed" fSays "the source changed"

## An untracked source file builds here and isn't in the tag, so the tagged source
## may not even compile. A module whose 'mod' line is committed and whose file
## isn't is the case that got through.
fWriteBuiltFrom art
fCheck "a clean tree is still accepted" fYes
echo "fn extra() {}" > extra.rs
fWriteBuiltFrom art
fCheck "an untracked source file is refused" fNot
fCheck "and the file is named" fSays "extra.rs"
rm -f extra.rs

## An ignored one isn't source, so it says nothing about the build.
mkdir -p ignored && echo scratch > ignored/thing
fWriteBuiltFrom art
fCheck "an ignored file leaves the tree clean" fYes

## The set has to be whole. --quick and --no-cross leave the native binary alone in
## there, and a package step that can't find its tool only warns, so a release went
## out with nothing for Windows to install and the checksums verified either way.
fWriteBuiltFrom art "" app-linux app-windows.exe
fCheck "an artifact set missing a target is refused" fNot
fCheck "and the missing file is named" fSays "app-windows.exe"
: > art/app-linux
fCheck "a set still missing one is refused" fNot
: > art/app-windows.exe
fCheck "a whole set is accepted" fYes

## A full run builds ARM64 only under --long or --arm, and its note then expects no ARM64 binary, so release.bash looks for them by name.
eval "$(sed -n '/^fMissingArm(){/,/^}/p' "${root}/utility/release.bash")"
fCheck "release.bash has the ARM64 check" test -n "$(declare -F fMissingArm)"
## the lifted fMissingArm reads both
# shellcheck disable=SC2034
mapfile -t CROSS_TARGETS < <(bash -c 'source "$1" && printf "%s\n" "${CROSS_TARGETS[@]}"' _ "${root}/config.bash")
# shellcheck disable=SC2034
EXE_NAME=app
mkdir -p armArt
fCheck "the config builds ARM64 for Linux and Windows" test "$(fMissingArm armArt 1.0)" = $'app-1.0-linux-arm64\napp-1.0-windows-arm64.exe'
: > armArt/app-1.0-linux-arm64
fCheck "a release missing the Windows ARM64 binary is refused" test "$(fMissingArm armArt 1.0)" = "app-1.0-windows-arm64.exe"
: > armArt/app-1.0-windows-arm64.exe
fCheck "one with both is accepted" test -z "$(fMissingArm armArt 1.0)"
unset CROSS_TARGETS
fCheck "and a config with no cross targets wants none" test -z "$(fMissingArm armArt-none 1.0)"

## The private release's checks run as a dry run before the tag, so a Mac build it would refuse stops the public release too, and a private repo that can't be written from here is skipped. A release went out once with its private half refused, and the tag then stopped a rerun.
eval "$(sed -n '/^fPrivateCheck(){/,/^}/p' "${root}/utility/release.bash")"
fCheck "release.bash has the private check" test -n "$(declare -F fPrivateCheck)"
privAt="$(grep -n 'fPrivateCheck "${privRelease}"' "${root}/utility/release.bash" | head -1 | cut -d: -f1 || true)"
tagAt="$(grep -n '^git tag -a' "${root}/utility/release.bash" | head -1 | cut -d: -f1 || true)"
fCheck "and runs it before the tag" test -n "${privAt}" -a -n "${tagAt}" -a "${privAt:-0}" -lt "${tagAt:-0}"
fakePriv="${work}/priv-release.bash"
fFakePriv(){ printf '#!/bin/sh
echo "$*" > "%s/priv-args"
%s
' "${work}" "${1}" > "${fakePriv}"; chmod +x "${fakePriv}"; }
privRc=0; privOut=""
fPriv(){ privRc=0; privOut="$(fPrivateCheck "${fakePriv}" /the/public/root)" || privRc=$?; }
fFakePriv 'echo "release v1 in x/y"; exit 0'
fPriv
fCheck "a private release that would pass goes ahead" test "${privRc}" = 0
fCheck "and was asked for a dry run" test "$(cat "${work}/priv-args")" = "--public /the/public/root --dry-run"
fFakePriv 'echo "a line before"; echo "private release: skipped, since x/y can'"'"'t be written from here"; exit 3'
fPriv
fCheck "one that can't be written is skipped" test "${privRc}" = 3
fCheck "and says why, on one line" test "${privOut}" = "private release: skipped, since x/y can't be written from here"
fFakePriv 'echo "private release: no silkterm-1-macos-arm64 in /dist" >&2; exit 1'
fPriv
fCheck "one that would fail stops the release" test "${privRc}" = 1
fCheck "and says why" bash -c '[[ "$1" == *"no silkterm-1-macos-arm64"* ]]' _ "${privOut}"

## The release notes name the build, read out of the binary's --version by
## release.bash's own pattern, lifted here so the two can't drift apart.
pattern="$(sed -n "s/^[[:space:]]*buildId=.*sed -n '\\(.*\\)' || true)\"$/\\1/p" "${root}/utility/release.bash")"
built="$(ls -t "${root}/../target/debug/silkterm" "${root}/../target/release/silkterm" 2>/dev/null | head -1 || true)"
if [[ -z "${pattern}" ]]; then
	echo "  FAIL release.bash's build number pattern was not found"; failures=$((failures + 1))
elif [[ -n "${built}" ]]; then
	got="$("${built}" --version | sed -n "${pattern}")"
	fCheck "release.bash reads the build number from --version" test -n "${got}"
	fCheck "and only the build number, with the copyright line under it" bash -c '[[ "$1" =~ ^[0-9a-z]+$ ]]' _ "${got}"
else
	echo "  skip reading the build number (no built binary)"
fi

## Remote git and gh go through gitsby where it is on PATH, and plain git and gh
## where it isn't. Stand-ins that print what they were asked.
stubs="${work}/stubs"; plain="${work}/plain"
mkdir -p "${stubs}" "${plain}"
for tool in gitsby git gh; do
	printf '#!/bin/sh\necho "%s $*"\n' "${tool}" > "${stubs}/${tool}"
	chmod +x "${stubs}/${tool}"
done
cp "${stubs}/git" "${stubs}/gh" "${plain}/"
helper="${root}/utility/include/remote-git.bash"
got="$(PATH="${stubs}:/usr/bin:/bin" bash -c 'source "$1"; fRemoteGit push origin main; fRemoteGh release view' _ "${helper}")"
fCheck "remote git and gh go through gitsby when it is there" \
	test "${got}" = $'gitsby raw git push origin main\ngitsby raw gh release view'
got="$(PATH="${plain}:/usr/bin:/bin" bash -c 'source "$1"; fRemoteGit push origin main; fRemoteGh release view' _ "${helper}")"
fCheck "and plain git and gh when it is not" \
	test "${got}" = $'git push origin main\ngh release view'

## Signing. The checksums file says the download wasn't corrupted; the signature
## is what says it came from here. It uses a throwaway key, signs the way
## release.bash signs, and checks with each installer's own verify function, so a
## retyped command can't pass where the installer fails.
if command -v ssh-keygen >/dev/null 2>&1; then
	keyDir="${work}/key"
	mkdir -p "${keyDir}"
	ssh-keygen -q -t ed25519 -N "" -C releases@silkterm -f "${keyDir}/id" </dev/null
	namespace="silkterm-release"
	tag="v0.0.0-test"
	mkdir -p "${work}/dl/${tag}" "${work}/inst"
	printf 'checksum line\n' > "${work}/dl/${tag}/sums.txt"
	ssh-keygen -Y sign -f "${keyDir}/id" -n "${namespace}" "${work}/dl/${tag}/sums.txt" >/dev/null 2>&1

	## install.bash, sourced: its entry block is guarded, the release page is a
	## folder, and fGet copies from it. fFail exits, so each run is a subshell.
	fBashInstaller(){
		cp "${1}" "${work}/inst/sums.txt"
		## the settings and fGet are read by the sourced function, not by us
		# shellcheck disable=SC2034,SC2329
		(
			# shellcheck source=/dev/null
			source "${root}/../install.bash"
			releaseSignPubkey="$(cat "${keyDir}/id.pub")"
			dlBase="${work}/dl"
			fGet(){ cp "${1}" "${2}"; }
			fVerifySignature "${work}/inst" sums.txt "${tag}"
		) >/dev/null 2>&1
	}
	fCheck "install.bash accepts a signed checksums file" fBashInstaller "${work}/dl/${tag}/sums.txt"

	printf 'checksum line tampered\n' > "${work}/tampered.txt"
	if fBashInstaller "${work}/tampered.txt"; then
		echo "  FAIL install.bash accepted a changed checksums file"; failures=$((failures + 1))
	else
		echo "  ok   install.bash refuses a changed one"
	fi

	## and a signature by a different key isn't the release key's
	ssh-keygen -q -t ed25519 -N "" -C other -f "${keyDir}/other" </dev/null
	rm -f "${work}/dl/${tag}/sums.txt.sig"   ## or ssh-keygen stops to ask about overwriting
	ssh-keygen -Y sign -f "${keyDir}/other" -n "${namespace}" "${work}/dl/${tag}/sums.txt" >/dev/null 2>&1
	if fBashInstaller "${work}/dl/${tag}/sums.txt"; then
		echo "  FAIL install.bash accepted another key's signature"; failures=$((failures + 1))
	else
		echo "  ok   install.bash refuses another key's signature"
	fi

	## install.ps1 the same way, wherever pwsh is. The driver makes its own key.
	if command -v pwsh >/dev/null 2>&1; then
		pwsh -NoProfile -File "${meDir}/verify-sign.ps1" -Installer "${root}/../install.ps1" || failures=$((failures + 1))
	else
		echo "  skip install.ps1 signing (no pwsh)"
	fi
else
	echo "  skip signing (no ssh-keygen)"
fi

if ((failures)); then echo "${failures} failed"; exit 1; fi
echo "all passed"

##	History:
##		- 20260908 JC: Created.
##		- 20260917 JC: The installers' own verify functions, and install.ps1 through verify-sign.ps1.
##		- 20261208: The ARM64 binaries are looked for by name.
##		- 20261210: The private release's dry run before the tag.
