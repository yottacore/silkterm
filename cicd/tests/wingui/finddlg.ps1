##	Copyright (C) 2026 Jim Collier
##	SPDX-License-Identifier: GPL-2.0-or-later

<#
.SYNOPSIS
	Find is an owned popup like Settings, but the terminal stays usable under
	it. Windows doesn't place an owned popup or give the focus back on its own,
	so both are checked here, along with a search up into the scrollback.
.NOTES
	History: At bottom of file.
#>

##	Test ID: dgyng


if (-not (fSessionUsable)) { fSkip "console session is locked - the dialog cannot be typed into" }

$cfg = Join-Path $OutDir "find-config.shcl"
fFreshConfig $cfg
$rows = Join-Path $OutDir "find-rows.cmd"
Set-Content -Path $rows -Encoding ascii -Value @("@echo off", "for /L %%i in (1,1,500) do echo row %%i end")
$got = Join-Path $OutDir "find-typed.txt"
Remove-Item $got -ErrorAction SilentlyContinue

$p = fStartSilk -Exe $Exe -SilkArgs @("--config=$cfg", "--columns", "110", "--rows", "32", "--shell=cmd.exe") -EnvVars @{}
$h = fWaitWindow $p 40
if (-not (fCheck "the terminal came up" ($h -ne [IntPtr]::Zero))) { fStop $p; return }
[void](fCheck "the terminal takes the foreground" (fFocus $h))
Start-Sleep -Seconds 4
fSend $rows
fPress "enter"
Start-Sleep -Seconds 3

fPress "ctrl+shift+f"
$d = fWaitOther -P $p -Known $h -Seconds 25
if (-not (fCheck "ctrl+shift+f opens Find" ($d -ne [IntPtr]::Zero))) { [void](fShot $h "find-none"); fStop $p; return }
Start-Sleep -Seconds 2
[void](fCheck "Find has the keyboard" (fForegroundIsOurs $d))
$first = fShot $d "find-open"
[void](fCheck "it drew something" ((fInk $first) -gt 0.02))

$r = fRect $d; $t = fRect $h; $area = fWorkArea
fNote "terminal $($t.w)x$($t.h) at $($t.x),$($t.y), Find $($r.w)x$($r.h) at $($r.x),$($r.y)"
##	Clear of the right edge, unless the work area pushed it back.
[void](fCheck "at the terminal's top right" (($r.x + $r.w / 2) -gt ($t.x + $t.w / 2) -and $r.y -ge $t.y -and $r.y -lt ($t.y + $t.h / 2)))
if ($area) { [void](fCheck "all on the usable screen" ($r.x -ge $area.x -and $r.y -ge $area.y -and ($r.x + $r.w) -le ($area.x + $area.w) -and ($r.y + $r.h) -le ($area.y + $area.h))) }

##	Row 123 is long out of view. Escape has to give the terminal the keyboard
##	back, or the copy goes nowhere.
Set-Clipboard -Value "nothing copied"
fSend "row 123"
fPress "enter"
Start-Sleep -Seconds 1
[void](fShot $h "find-match")
fPress "escape"
Start-Sleep -Seconds 1
[void](fCheck "escape closes Find" (-not ([SilkEnum]::All([uint32]$p.Id) -contains $d)))
[void](fCheck "and the terminal has the keyboard again" (fForegroundIsOurs $h))
fPress "ctrl+shift+c"
Start-Sleep -Seconds 1
$copied = Get-Clipboard -Raw
[void](fCheck "the match is still selected ($copied)" ("$copied".Trim() -eq "row 123"))

fPress "ctrl+shift+f"
$d = fWaitOther -P $p -Known $h -Seconds 25
Start-Sleep -Seconds 1
[void](fFocus $h)
fSend "echo typed>$got"
fPress "enter"
Start-Sleep -Seconds 1
[void](fCheck "the terminal takes typing with Find open" (Test-Path -LiteralPath $got))
[void](fCheck "and Find stays up" ([SilkEnum]::All([uint32]$p.Id) -contains $d))
fStop $p

##	History:
##		- 20261221 JC: Created.
