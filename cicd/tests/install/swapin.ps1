#!/usr/bin/env pwsh

##	Copyright (C) 2026 Jim Collier
##	SPDX-License-Identifier: GPL-2.0-or-later

<#
.SYNOPSIS
	Check that install.ps1 never leaves a Windows install without a program.
.DESCRIPTION
	Lifts fSwapIn out of install.ps1 and runs it on plain files, so it works on
	any system. A staged file that isn't there stands in for one that can't be
	moved. windows.ps1 has the same case with a file that is really locked.
.PARAMETER Installer
	Path to install.ps1. Default: the one in this repo.
.NOTES
	Exit: 0 when every check passed, 1 otherwise.
	History: At bottom of file.
#>

##	Test ID: dgz08

[CmdletBinding()]
param(
	[string]$Installer = (Join-Path $PSScriptRoot '../../../install.ps1')
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '../_testdir.ps1'); fTestDir_Use
. (Join-Path $PSScriptRoot '../../utility/include/saferm.ps1')

$text = [System.IO.File]::ReadAllText((Resolve-Path -LiteralPath $Installer).Path)
$m = [regex]::Match($text, '(?ms)^function fSwapIn \{\r?\n.*?^\}\r?$')
if (-not $m.Success) { Write-Output "  FAIL no fSwapIn found in $Installer"; fTestDir_End 1; exit 1 }
. ([scriptblock]::Create($m.Value))

$failures = 0
function fCheck { param([string]$What, [bool]$Ok)
	if ($Ok) { Write-Output "  ok   $What" } else { Write-Output "  FAIL $What"; $script:failures++ }
}

$work = Join-Path ([System.IO.Path]::GetTempPath()) ('silk-swapin-' + [System.IO.Path]::GetRandomFileName())
$null = New-Item -ItemType Directory -Path $work
$dest = Join-Path $work 'silkterm.exe'
$staged = Join-Path $work '.silkterm-new-x'
function fHas { param([string]$Path, [string]$What) return (Test-Path -LiteralPath $Path) -and [System.IO.File]::ReadAllText($Path) -eq $What }
function fNames { return (@(Get-ChildItem -LiteralPath $work -Force | ForEach-Object { $_.Name }) | Sort-Object) -join ' ' }
try {
	[System.IO.File]::WriteAllText($staged, 'one')
	fSwapIn $staged $dest
	fCheck 'a first install moves it in' ((fHas $dest 'one') -and (fNames) -eq 'silkterm.exe')

	[System.IO.File]::WriteAllText($staged, 'two')
	[System.IO.File]::WriteAllText("$dest.old-before", 'zero')
	[System.IO.File]::WriteAllText((Join-Path $work '.silkterm-new-before'), 'zero')
	fSwapIn $staged $dest
	fCheck 'an upgrade replaces it and removes every old and staged copy' ((fHas $dest 'two') -and (fNames) -eq 'silkterm.exe')

	[System.IO.File]::WriteAllText("$dest.old-before", 'zero')
	$said = ''
	try { fSwapIn (Join-Path $work 'gone') $dest } catch { $said = "$_" }
	fCheck 'one that can''t move in is an error' ($said -ne '')
	fCheck 'and the old program is back' (fHas $dest 'two')
	fCheck 'with no other old copy removed yet' ((fNames) -eq 'silkterm.exe silkterm.exe.old-before')
} finally {
	$null = fSafeRm_Under ([System.IO.Path]::GetTempPath()) $work
}

if ($failures) { Write-Output "$failures failed"; fTestDir_End 1; exit 1 }
Write-Output 'all passed'
fTestDir_End 0
exit 0

##	History:
##		- 20261222: Created.
