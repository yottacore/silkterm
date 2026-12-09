##	Copyright (C) 2026 Jim Collier
##	SPDX-License-Identifier: GPL-2.0-or-later

<#
.SYNOPSIS
	"Minutes when hidden" on a window a third-party virtual desktop manager has put away, while its shell keeps printing.
.DESCRIPTION
	"Minutes when hidden" is 1 and "Minutes otherwise" 30, and the shell prints a line a second throughout. Each arm has to be taken as hidden within a few seconds, let its device go within a minute and a quarter, and be taken as shown once put back.
	- hide: hidden with SW_HIDE, as VirtuaWin does by default.
	- park: moved off every monitor while it keeps the focus, as VirtuaWin's other way does, and some tiling managers.
	Not in the pipeline: about 3 minutes, close to the harness limit.
.NOTES
	History: At bottom of file.
#>

##	Test ID: dgc3d
##	Box: gpu


if (-not (fSessionUsable)) { fSkip "console session is locked - nothing can be typed or grabbed" }

Add-Type -Namespace IdleAway -Name Win -MemberDefinition '[DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int w, int hh, uint f);'

##	The log so far. The file is still open for writing, so it is read shared.
function fLog([string]$Path) {
	try {
		$fs = [IO.File]::Open($path, 'Open', 'Read', 'ReadWrite')
		$text = (New-Object IO.StreamReader $fs).ReadToEnd()
		$fs.Close()
		$text
	} catch { "" }
}

##	True once the log matches, polled every quarter second for up to $Seconds.
function fWaitLog([string]$Path, [string]$Pattern, [int]$Seconds) {
	for ($i = 0; $i -lt 4 * $seconds; $i++) {
		if ((fLog $path) -match $pattern) { return $true }
		Start-Sleep -Milliseconds 250
	}
	$false
}

foreach ($arm in @("hide", "park")) {
	$cfg = Join-Path $RunDir "idleaway-$arm.shcl"
	fFreshConfig $cfg @("window:", "`tidle_release: true", "`tidle_release_hidden_min: 1", "`tidle_release_min: 30")
	New-Item -ItemType Directory -Force -Path $script:shotDir | Out-Null
	$err = Join-Path $script:shotDir "idleaway-$arm.txt"
	[Environment]::SetEnvironmentVariable("SILK_IDLEDBG", "1")
	$p = Start-Process $Exe -ArgumentList @("--config=$cfg", "--columns", "100", "--rows", "30", "--shell=cmd.exe") -RedirectStandardError $err -PassThru
	[Environment]::SetEnvironmentVariable("SILK_IDLEDBG", $null)
	fTrack $p
	$h = fWaitWindow $p 40
	if (-not (fCheck "$arm a window came up" ($h -ne [IntPtr]::Zero))) { fStop $p; continue }
	Start-Sleep -Seconds 2
	[void](fFocus $h)
	fSend "for /L %i in (0,0,1) do @(echo idleaway-$arm & ping -n 2 127.0.0.1 >nul)"
	fPress "enter"
	Start-Sleep -Seconds 3

	$r = fRect $h
	$put = Get-Date
	if ($arm -eq "hide") {
		[void][Silk.Win]::ShowWindow($h, 0)   ## SW_HIDE
		[void](fCheck "$arm taken as hidden" (fWaitLog -Path $err -Pattern 'hidden, as a desktop manager does' -Seconds 5))
	} else {
		##	SWP_NOSIZE, SWP_NOZORDER, SWP_NOACTIVATE
		[void][IdleAway.Win]::SetWindowPos($h, [IntPtr]::Zero, -20000, -20000, 0, 0, 0x15)
		[void](fCheck "$arm taken as hidden" (fWaitLog -Path $err -Pattern 'off every monitor' -Seconds 5))
		fNote "$arm parked, foreground ours: $(fForegroundIsOurs $h)"
	}
	$released = fWaitLog -Path $err -Pattern 'device released' -Seconds 80
	fNote "$arm released: $released, $([int]((Get-Date) - $put).TotalSeconds) s after it was put away"
	[void](fCheck "$arm let its device go within a minute and a quarter while printing" $released)

	if ($arm -eq "hide") {
		[void][Silk.Win]::ShowWindow($h, 8)   ## SW_SHOWNA
	} else {
		[void][IdleAway.Win]::SetWindowPos($h, [IntPtr]::Zero, $r.x, $r.y, 0, 0, 0x15)
	}
	[void](fCheck "$arm taken as shown once put back" (fWaitLog -Path $err -Pattern 'seen again' -Seconds 5))
	[void](fFocus $h)
	[void](fCheck "$arm takes its device back" (fWaitLog -Path $err -Pattern 'device rebuilt' -Seconds 5))

	fStop $p
	Start-Sleep -Milliseconds 500
	foreach ($line in ((fLog $err) -split "`r?`n" | Where-Object { $_ } | Select-Object -Last 30)) { fNote "dbg $line" }
}

##	History:
##		- 20261208: Created.
