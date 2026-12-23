# >>> SilkTerm shell integration >>>
# Reports this shell's directory to the terminal, so a new tab, pane, or window
# opens where this shell is. PowerShell keeps its location to itself, so there's
# nothing for a terminal to read unless the shell says so. Nothing is drawn on
# screen, and a terminal that doesn't understand the sequence ignores it.
# It also sets a git-aware prompt, but only when the prompt is still the stock
# one, so your own prompt is never replaced.
# Delete this block to switch it off, and SilkTerm won't put it back. SilkTerm
# does keep the block itself up to date, so an edit made inside the 2 markers
# is replaced on a later launch. Copy it out below them to make it yours.
if ($Host.Name -eq 'ConsoleHost' -and -not [Console]::IsOutputRedirected) {
	function global:__SilkTermReportDir {
		$dir = $ExecutionContext.SessionState.Path.CurrentLocation.ProviderPath
		if ($dir) { Write-Host -NoNewline ("{0}]9;9;`"{1}`"{0}\" -f [char]27, $dir) }
	}
	# Is this still the prompt PowerShell comes with? Its own help link is the
	# marker. A prompt anybody has written, or that oh-my-posh or starship
	# installed, won't have it. Only the stock one is replaced.
	$__SilkTermStock = (-not $function:prompt) -or ($function:prompt.ToString() -match 'LinkID=225750')

	# Everything below builds the prompt. It's worked out once, at load, since
	# none of it changes while the session runs, and the prompt is drawn after
	# every command.
	$global:__SilkTermHasGit = [bool](Get-Command git -CommandType Application -ErrorAction SilentlyContinue)
	$global:__SilkTermRemotes = @{}
	# The console goes to UTF-8 so that a branch name with a non-ASCII character
	# in it decodes, and so nothing downstream has to guess. The prompt itself
	# is written as wide characters and gets to the screen either way.
	try { [Console]::OutputEncoding = New-Object Text.UTF8Encoding $false } catch { }
	# Code points rather than literal glyphs, because 5.1 reads a file without a
	# byte-order mark as ANSI. Both marks are the light ones, since a light check
	# beside the heavy cross reads as 2 different weights, which is what they are.
	$global:__SilkTermGlyphs = @{ Yes = [string][char]0x2713; No = [string][char]0x2717; Up = [string][char]0x2191; Down = [string][char]0x2193; Join = [string][char]0xE0B0 }
	# Root gets a different decorator, the way a unix prompt does.
	$global:__SilkTermAdmin = $false
	try {
		if ($PSVersionTable.PSVersion.Major -lt 6 -or $IsWindows) {
			$id = [Security.Principal.WindowsIdentity]::GetCurrent()
			$global:__SilkTermAdmin = (New-Object Security.Principal.WindowsPrincipal $id).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
		}
		else { $global:__SilkTermAdmin = [Environment]::UserName -eq 'root' }
	}
	catch { }
	# A machine you're logged into by mistake should look wrong right away, so the
	# host name can be colored per machine. Set $SilkTermHostColor above this
	# block, since a line added here is replaced on a later launch. For example:
	#   if ([Environment]::MachineName -eq 'myserver') { $SilkTermHostColor = '1;31' }
	$global:__SilkTermHostColor = if ($global:SilkTermHostColor) { $global:SilkTermHostColor } else { '1;37' }

	function global:__SilkTermPaint {
		param([string]$Code, [string]$Text)
		"$([char]27)[${Code}m$Text$([char]27)[0m"
	}

	# Colored blocks joined by arrows, from (background, text color, text) rows. An
	# arrow is the last block's background drawn as text, and those codes are 10
	# apart, 48;5;n and 38;5;n included.
	function global:__SilkTermBlocks {
		param([object[]]$Blocks)
		$out = ''
		$last = ''
		foreach ($block in $Blocks) {
			if ($last) { $out += __SilkTermPaint "0;$last;$($block[0])" $global:__SilkTermGlyphs.Join }
			$out += __SilkTermPaint "0;$($block[1]);$($block[0])" " $($block[2]) "
			$first, $rest = "$($block[0])" -split ';', 2
			$last = "$([int]$first - 10)" + $(if ($rest) { ";$rest" })
		}
		$out + (__SilkTermPaint "0;$last" $global:__SilkTermGlyphs.Join)
	}

	# The top of the working tree this directory is in, or $null. Walking up for
	# a .git entry costs a few file tests, but asking git costs a process, on
	# every prompt, in every directory that isn't a repository.
	function global:__SilkTermRepoRoot {
		param([string]$Start)
		$ErrorActionPreference = 'Continue'
		$ceilings = "$env:GIT_CEILING_DIRECTORIES" -split [IO.Path]::PathSeparator
		$dir = $Start
		while ($dir) {
			$git = Join-Path $dir '.git'
			if ((Test-Path -LiteralPath $git -PathType Leaf) -or (Test-Path -LiteralPath (Join-Path $git 'HEAD'))) { return $dir }
			# Git doesn't look above a bare repository, and the inside of a .git
			# folder counts as one.
			if ((Test-Path -LiteralPath (Join-Path $dir 'HEAD')) -and (Test-Path -LiteralPath (Join-Path $dir 'objects')) -and (Test-Path -LiteralPath (Join-Path $dir 'refs'))) { return $null }
			# Git goes up from where a link leads, so there only git can say.
			if ((Get-Item -LiteralPath $dir -Force -ErrorAction Ignore).LinkType) { return (& git rev-parse --show-toplevel 2>$null) -as [string] }
			$parent = Split-Path -Parent $dir
			if (-not $parent -or $parent -eq $dir -or $ceilings -contains $parent) { return $null }
			$dir = $parent
		}
		return $null
	}

	# Options that keep git status from running any command the repository's own
	# config names, just from a cd into it. A downloaded one can name plenty. Gives
	# nothing if there's one that can't be turned off.
	function global:__SilkTermGitSafe {
		param([string]$Root)
		# Both git calls start at the top, with that as the work tree whatever
		# core.worktree says. Git status goes there before it reads the config and
		# git config doesn't, and an include can depend on the folder. So without
		# this, one could see a command the other didn't.
		$top = '-C', $Root, "--work-tree=$Root"
		$keys = '^(filter\.|include|lfs\.(storage$|extension\.)|core\.bare$)'
		$scan = & git @top config --show-scope --get-regexp $keys 2>$null
		# Git before 2.26 can't say whose setting it is, so there every filter counts
		# as the repository's.
		if ($LASTEXITCODE -eq 129) { $scan = & git @top config --get-regexp $keys 2>$null }
		if ($LASTEXITCODE -gt 1) { return }
		$names = @()
		$name = ''
		$lfs = $false
		$skipLfs = $false
		# Each setting starts a line, whatever its value has in it. So a line break
		# in a value can add a line here, but can't hide one.
		foreach ($line in $scan) {
			$trusted = $line -cmatch '^(system|global|command)\t'
			$line = $line -creplace '^[a-z]+\t', ''
			if ($line -cmatch '^lfs\.') { $skipLfs = $true }
			elseif ($line -cmatch '^filter\.lfs\.[^. ]+( |$)') { $lfs = $true }
			elseif ($trusted) { continue }
			# Only the name is used, never the value. A repeat does no harm, and
			# weeding them all out took a second with thousands.
			elseif ($line -cmatch '^filter\.([A-Za-z0-9._/+-]+)\.[A-Za-z0-9-]+( |$)') { if ($Matches[1] -cne $name) { $name = $Matches[1]; $names += $name } }
			elseif ($line -cmatch '^filter\.') { return }
			# On Windows that's a path on a server, which could answer git status
			# with something else than it did here.
			elseif ($line -cmatch '^include.*\.path [/\\]{2}') { return }
			elseif ($line -ceq 'core.bare true') {
				# It has no files to show, but a work tree added to one does.
				$git = Join-Path $Root '.git'
				if (-not (Test-Path -LiteralPath $git -PathType Leaf) -or "$(Get-Content -LiteralPath $git -TotalCount 1)" -notmatch '[/\\]worktrees[/\\]') { return }
			}
		}
		$top
		# A search for renames can read files a partial clone doesn't have.
		'--no-optional-locks', '-c', 'core.fsmonitor=false', '-c', 'status.renames=false'
		foreach ($name in $names) {
			'-c', "filter.$name.clean=", '-c', "filter.$name.process=", '-c', "filter.$name.required=false"
		}
		# Git LFS runs any extension the config names, so it gets its standard
		# commands with the config out of its sight. Then it can't know of an
		# extension or a storage folder set up on purpose either, and would store a
		# second copy of the file, so it's off for those.
		if ($lfs -or $skipLfs) {
			$clean, $process = if ($skipLfs) { '', '' } else { 'GIT_CONFIG=/dev/null git-lfs clean -- %f', 'GIT_CONFIG=/dev/null git-lfs filter-process' }
			'-c', "filter.lfs.clean=$clean", '-c', "filter.lfs.process=$process", '-c', 'filter.lfs.required=false'
		}
	}

	# Branch, clean, and in step with the upstream, from one call. The v2 format
	# gives all 3. The branch header lines start with #, and any other line is a
	# change, such as a modified file or an untracked one.
	function global:__SilkTermGitState {
		param([string]$Root)
		$prev = $ErrorActionPreference
		$ErrorActionPreference = 'Continue'
		# A partial clone fetches what it lacks with a command its config can name.
		# Git before 2.45 only heeds the last variable. A submodule has a config of
		# its own, so git doesn't look inside for edits. Only git config heeds
		# GIT_CONFIG, so it would list another file's settings.
		$keep = $env:GIT_CONFIG, $env:GIT_NO_LAZY_FETCH, $env:GIT_ALLOW_PROTOCOL
		try {
			$env:GIT_CONFIG, $env:GIT_NO_LAZY_FETCH, $env:GIT_ALLOW_PROTOCOL = $null, '1', 'none'
			$safe = __SilkTermGitSafe $Root
			if (-not $safe) { return $null }
			$lines = & git @safe status --porcelain=v2 --branch --ignore-submodules=dirty 2>$null
		}
		finally {
			$env:GIT_CONFIG, $env:GIT_NO_LAZY_FETCH, $env:GIT_ALLOW_PROTOCOL = $keep
			$ErrorActionPreference = $prev
		}
		if (-not $lines) { return $null }
		$branch = ''
		$ab = $null
		$clean = $true
		foreach ($line in $lines) {
			if ($line.StartsWith('# branch.head ')) { $branch = ($line -split ' ', 3)[2] }
			elseif ($line.StartsWith('# branch.ab ')) { $ab = ($line -split ' ', 3)[2] }
			elseif (-not $line.StartsWith('#')) { $clean = $false }
		}
		# Without a branch.ab line there's no upstream, so nothing to be level with.
		$ahead = 0
		$behind = 0
		$level = $false
		if ($ab -match '^\+(\d+) -(\d+)$') {
			$ahead = [int]$Matches[1]
			$behind = [int]$Matches[2]
			$level = ($ahead -eq 0 -and $behind -eq 0)
		}
		# The remote the branch tracks, else origin, else the first one. It's fine
		# if there isn't one. It's looked up once per branch rather than at every
		# prompt, and again once the branch gains an upstream, since that can name
		# a different remote.
		$key = "$Root`n$branch`n$($null -ne $ab)"
		if (-not $global:__SilkTermRemotes.ContainsKey($key)) {
			$prev = $ErrorActionPreference
			$ErrorActionPreference = 'Continue'
			$remote = $null
			if ($branch -ne '(detached)') { $remote = (& git config --get "branch.$branch.remote" 2>$null) -as [string] }
			if (-not $remote -or $remote -eq '.') {
				# A remote's name is case-sensitive to git, so Origin isn't origin.
				$names = @(& git remote 2>$null)
				$remote = if ($names -ccontains 'origin') { 'origin' } else { $names | Select-Object -First 1 }
			}
			$url = $null
			if ($remote) { $url = (& git config --get "remote.$remote.url" 2>$null) -as [string] }
			$ErrorActionPreference = $prev
			if ($url) {
				# An ssh remote reads git@host:owner/repo. The part before the @ is
				# the same on every line and doesn't tell anybody anything.
				$at = $url.IndexOf('@')
				if ($at -ge 0) { $url = $url.Substring($at + 1) }
			}
			$global:__SilkTermRemotes[$key] = $url
		}
		@{ Branch = $branch; Clean = $clean; Synced = $level; Ahead = $ahead; Behind = $behind; Remote = $global:__SilkTermRemotes[$key] }
	}

	function global:__SilkTermPrompt {
		$dec = if ($global:__SilkTermAdmin) { '#' } else { '>' }
		$dec = $dec * ($NestedPromptLevel + 1)
		$dir = "$($ExecutionContext.SessionState.Path.CurrentLocation)"
		# An ordinary prompt, for anyone who wants one back for a session.
		if ($env:X9PS1_STANDARD -eq '1') { return "PS $dir$dec " }
		$home_ = $HOME
		if ($home_ -and $dir.StartsWith($home_, [StringComparison]::OrdinalIgnoreCase)) {
			$dir = '~' + $dir.Substring($home_.Length)
		}
		$v = $PSVersionTable.PSVersion
		$git = $null
		if ($global:__SilkTermHasGit -and $PWD.Provider.Name -eq 'FileSystem') {
			$root = __SilkTermRepoRoot $PWD.ProviderPath
			if ($root) { $git = __SilkTermGitState $root }
		}
		$counts = ''
		if ($git) {
			if ($git.Ahead) { $counts += $global:__SilkTermGlyphs.Up + $git.Ahead }
			if ($git.Behind) { $counts += $global:__SilkTermGlyphs.Down + $git.Behind }
		}
		# SilkTerm sets this in its own panes, and draws the arrows itself. This
		# profile loads in other terminals too, where the font may not have them.
		if ($env:X9PS1_STYLE -eq 'powerline') {
			# The block colors, and white or black text on them, are fixed, since a
			# theme's own can be too close to each other. They have to match in 3
			# places: here, x9ps1-git, and SilkTerm's copy of it. Only a color given
			# to a host by name can differ.
			$white, $black = '38;5;231', '38;5;16'
			# The host's color is the background here. White is the default, so
			# that one is teal, to go with the rest.
			$hostBg, $hostFg = '48;2;44;100;104', $white
			if ($global:__SilkTermHostColor -match '(?:^|;)([39][0-7])$' -and $Matches[1] -notin '37', '97') {
				$hostBg = [int]$Matches[1] + 10
				$hostFg = if ($hostBg -in 41, 44, 45, 100) { 97 } else { 30 }
			}
			$blocks = @(
				, @('48;2;66;70;80', $white, "PS $($v.Major).$($v.Minor) $(Get-Date -Format 'ddd HH:mm:ss')")
				, @($hostBg, $hostFg, "$([Environment]::UserName)@$([Environment]::MachineName)")
				, @('48;2;56;88;134', $white, $dir)
			)
			if (-not $git) { return (__SilkTermBlocks $blocks) + ' ' + (__SilkTermPaint '2;37' $dec) + ' ' }
			if ($git.Remote) { $blocks += , @('48;2;104;82;138', $white, $git.Remote) }
			$marks = foreach ($ok in $git.Clean, $git.Synced) { if ($ok) { $global:__SilkTermGlyphs.Yes } else { $global:__SilkTermGlyphs.No } }
			$text = "$($git.Branch) $(-join $marks) $counts".TrimEnd()
			$blocks += , @($(if ($git.Clean) { '48;2;122;184;130' } else { '48;2;160;62;62' }), $(if ($git.Clean) { $black } else { $white }), $text)
			return (__SilkTermBlocks $blocks) + "`n" + (__SilkTermPaint '2;37' $dec) + ' '
		}
		# The version, because 2 PowerShells look alike at a prompt.
		$out = __SilkTermPaint '2;37' "[PS $($v.Major).$($v.Minor)]"
		$out += ' ' + (__SilkTermPaint '2;36' (Get-Date -Format 'ddd HH:mm:ss'))
		$out += ' ' + (__SilkTermPaint '0;32' ([Environment]::UserName))
		$out += (__SilkTermPaint '2;37' '@')
		$out += (__SilkTermPaint $global:__SilkTermHostColor ([Environment]::MachineName))
		$out += (__SilkTermPaint '2;37' ':')
		$out += (__SilkTermPaint '0;37' $dir)
		if ($git) {
			$mark = { param($ok) __SilkTermPaint $(if ($ok) { '7;32' } else { '7;31' }) $(if ($ok) { $global:__SilkTermGlyphs.Yes } else { $global:__SilkTermGlyphs.No }) }
			$out += ' ' + (__SilkTermPaint '2;37' '[') + ' '
			if ($git.Remote) { $out += (__SilkTermPaint '0;35' $git.Remote) + (__SilkTermPaint '2;37' ':') }
			$out += (__SilkTermPaint '1;36' $git.Branch) + ' '
			# One mark for everything committed, and one for level with the upstream.
			$out += (& $mark $git.Clean) + (& $mark $git.Synced)
			if ($counts) { $out += ' ' + (__SilkTermPaint '1;32' $counts) }
			$out += ' ' + (__SilkTermPaint '2;37' ']')
			# The first line is long in a repository, so the typing starts on its own.
			$out += "`n"
			$sep = ''
		}
		else { $sep = ' ' }
		$out + $sep + (__SilkTermPaint '2;37' $dec) + ' '
	}
	if ($null -ne $ExecutionContext.SessionState.InvokeCommand.PSObject.Properties['LocationChangedAction']) {
		# PowerShell 6+ can be told about the location itself, which leaves the
		# prompt alone. oh-my-posh, starship, and a hand-written prompt all keep
		# working, and anything already using this hook is called first. A second
		# load, such as `. $PROFILE` again, finds its own handler there and keeps
		# the one from before it, or every change would report twice.
		$__SilkTermHook = $ExecutionContext.SessionState.InvokeCommand.LocationChangedAction
		if (-not ($__SilkTermHook -and [object]::ReferenceEquals($__SilkTermHook, $global:__SilkTermOwnHook))) {
			$global:__SilkTermPrevLocation = $__SilkTermHook
		}
		# The hook stores a delegate, which & can't call.
		$ExecutionContext.SessionState.InvokeCommand.LocationChangedAction = {
			if ($global:__SilkTermPrevLocation) { $global:__SilkTermPrevLocation.Invoke($args[0], $args[1]) }
			__SilkTermReportDir
		}
		$global:__SilkTermOwnHook = $ExecutionContext.SessionState.InvokeCommand.LocationChangedAction
		if ($__SilkTermStock) { function global:prompt { __SilkTermPrompt } }
	}
	else {
		# Windows PowerShell 5.1 doesn't have that hook, so wrap whatever prompt is
		# in place rather than replacing it. A second load finds its own wrapper in
		# place, and wrapping that would call itself until the stack runs out.
		if (-not ($function:prompt -and $function:prompt.ToString() -match '__SilkTermPrevPrompt')) {
			$global:__SilkTermPrevPrompt = if ($__SilkTermStock) { $null } else { $function:prompt }
		}
		function global:prompt {
			__SilkTermReportDir
			if ($global:__SilkTermPrevPrompt) { & $global:__SilkTermPrevPrompt }
			else { __SilkTermPrompt }
		}
	}
	__SilkTermReportDir
}
# <<< SilkTerm shell integration <<<
