<!-- markdownlint-disable MD007 -- Indent count -->
<!-- markdownlint-disable MD010 -- No hard tabs -->
<!-- markdownlint-disable MD033 -- No inline html -->
<!-- markdownlint-disable MD055 -- Table pipe style [Expected: leading_and_trailing; Actual: leading_only; Missing trailing pipe] -->
<!-- markdownlint-disable MD041 -- First line in a file should be a top-level heading -->

# Shell integration

SilkTerm opens a new tab, split, or window in the directory the current pane is in. To do that it has to know where that pane's shell is, and for most shells it asks the operating system. It reads the shell process's own working directory, and nothing needs setting up.

Some shells never tell the operating system where they are. PowerShell is an example. `Set-Location` changes PowerShell's own idea of where it is, but leaves the process itself in the directory it was launched in, so there isn't anything to read. The same applies to any session where the shell you're typing at isn't the process SilkTerm started, such as an `ssh` session, a container, or a REPL that keeps its own location.

Every terminal fixes this the same way, by having the shell report where it is in a short escape sequence. SilkTerm listens for 2 forms of it and takes either.

- **OSC 7**, a `file://` URL. It's what the unix shells emit, and what GNOME Terminal, WezTerm, kitty, and others read.

- **OSC 9;9**, a plain path. It's the ConEmu form that Windows Terminal documents. A PowerShell profile already set up for Windows Terminal works here unchanged.

What the shell reports wins over what the operating system can see. A reported directory that no longer exists on this machine is ignored, and what the operating system says is used instead. That's also why a path reported from the far side of an `ssh` is rejected, since an OSC 7 URL that names another machine is never trusted.

## PowerShell: SilkTerm does this for you

A few seconds after launch, SilkTerm looks for the PowerShells you have installed and adds the block below to each one's profile. You don't have to do anything, and it happens once.

What it won't do:

- **Touch a profile that already reports.** Its own marker, or any other OSC 7 or OSC 9;9 already in the file, means somebody has this in hand, and the file is left exactly as it is. A Windows Terminal setup or oh-my-posh both count.

- **Rewrite what's there.** The block is appended, after a copy of the profile is saved beside it as `Microsoft.PowerShell_profile.ps1.silkterm-backup`. Everything above and below the 2 markers stays exactly as you wrote it.

- **Put it back.** Deleting the block is how you switch it off. Nothing restores it, because a note beside your usual config records which profiles were written to, so an empty one is left alone. A launch with `--config` reads and keeps the same note, since the profiles are the same whichever config it uses.

- **Replace a prompt you chose.** If your prompt is still the one PowerShell comes with, the block swaps in a git-aware one (below). If it's anything else, including oh-my-posh, starship, or a `prompt` function of your own, it's left alone. On PowerShell 6+ the prompt isn't touched at all, and on Windows PowerShell 5.1, which doesn't have any other hook, yours is wrapped rather than replaced.

- **Write a file the shell would refuse to read.** If PowerShell's execution policy blocks script files, the block would only turn every launch into a red execution-policy error, so the profile is left alone and a line says which shell and why. Windows PowerShell 5.1 is commonly in that state. `Get-ExecutionPolicy` shows it, and `Set-ExecutionPolicy -Scope CurrentUser RemoteSigned` is the usual fix. That's your call to make rather than SilkTerm's.

It does keep the block itself up to date. It gains things over time, such as the git-aware prompt, and only the text between the 2 markers is ever rewritten. If you want to change what the block does, copy it out below the markers and edit that copy, or your edits will be replaced on a later launch.

To switch the whole thing off before it ever runs, set `shell.integration: false` in the config, or clear "Update PowerShell profiles" on the Shell tab of Settings.

### The prompt

Once the block is in place, a stock prompt reads like this. Inside SilkTerm the same parts are in colored blocks, as below.

~~~text
[PS 7.6] Mon 09:41:22 you@yourbox:~/projects/silkterm [ github.com:you/silkterm.git:dev ✓✘ ]
>
~~~

Left to right: which PowerShell this is, because 2 of them look alike at a prompt; the day and time the prompt was drawn; who and where; and the directory, with your home folder shortened to `~`.

The part in brackets only appears inside a git working tree, and the 2 marks at the end of it are a check or a cross:

- The first says everything is committed. A modified file or an untracked one turns it red.

- The second says the branch is level with its upstream, so there's nothing to push or pull. A branch without any upstream counts as not level.

When the branch is ahead or behind, the counts follow the marks, such as `↑2↓1`. The name in front of the branch is the remote the branch tracks, else `origin`, else the first remote there is. A repository without a remote shows the branch alone.

When the brackets are there the typing moves to a second line, since the first line is long by then. Outside a repository the prompt is one line. Either way it ends in the usual `>`.

The same prompt appears on Windows PowerShell 5.1 (`[PS 5.1] ...`) and on PowerShell 7 wherever it runs, macOS and Linux included. The block puts the console on the UTF-8 code page, so a branch name with a non-ASCII character in it reads correctly.

It costs 2 `git` calls per prompt, and one more the first time a branch is seen. It also takes one more if the repository's config includes another file, or has a value the prompt can't read by itself, such as a Windows path. Outside a working tree there aren't any calls, because the search for a `.git` folder is done in the shell.

A downloaded repository's own config can name commands that a plain `git status` runs. The prompt turns those off, so that a `cd` into one shouldn't run anything from it. A few things look different because of that:

- A filter set in the repository's own `.git/config` isn't run, so a file it applies to can show as changed until `git status` is run by hand. One set with `git config --global` runs as usual, and so does Git LFS either way.

- Git LFS is turned off too if the config sets up an extension or a storage folder for it, even with `--global`.

- Edits inside a submodule don't count as changes until they're committed there.

- Fetching is turned off for a partial clone. If git needs a missing commit or folder for the status, the brackets are left out. Git before 2.45 can't be told not to fetch in every case, so with those versions they're always left out.

- The folder with the `.git` in it is always taken as the work tree, even if `core.worktree` names another one.

- The brackets are left out if the repository, or any of its config, is on a network share, even one you opened on purpose. The prompt goes by how the path is written, so a path with 2 slashes in a row, or with a character Windows doesn't allow in a name, counts as a share on any system. The same goes for a file the config includes, and for a folder in `objects/info/alternates`.

- The brackets are also left out if any other setting in the repository's own config has 2 slashes in a row, since a newer git may look for a file there. Web addresses, the addresses of remotes and submodules, branch descriptions, and aliases are fine, and so is anything set with `git config --global`.

- The brackets are left out if a line or a value in the repository's config is over 4,096 characters.

- A `.lfsconfig` file has to pass the same checks as the repository's config, since Git LFS has git read it.

- The brackets are left out if a file that the repository's config includes has an include of its own. The same goes for a folder in `objects/info/alternates` with alternates of its own.

- Git gets 2 seconds to read the config, and 5 for the status. If that isn't enough, the brackets are left out, and that repository isn't asked again for a minute. Git is stopped, and so is any Git LFS it started. Without a limit, a named pipe in a download would make git wait forever. A very large repository can take that long too, the first time after a restart.

`X9PS1_STANDARD=1` in a session puts an ordinary `PS C:\path>` prompt back, the same way it does for the bash prompt below. To take the whole thing back, define your own `prompt` **below** the block. Anything of yours is detected on the next launch and left alone from then on.

Inside SilkTerm it's drawn as colored blocks joined by arrows, unless `shell.prompt_style` is `plain`. SilkTerm tells its panes which through `X9PS1_STYLE`. Another terminal doesn't set that, so it shows the plain one above.

The look is a port of [x9ps1-git](https://github.com/jim-collier/x9ps1-git), the bash prompt described further down, so a PowerShell pane and a bash pane read the same. It's one block rather than a script on disk because a script would mean starting a process for every prompt.

This is the block, if you'd rather paste it in yourself. Use `notepad $PROFILE`, and create the file if it isn't there:

~~~powershell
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
		# A control character in a folder's name could end the sequence early, so that
		# folder isn't reported.
		if ($dir -and $dir -cnotmatch '\p{Cc}') { Write-Host -NoNewline ("{0}]9;9;`"{1}`"{0}\" -f [char]27, $dir) }
	}
	# Is this still the prompt PowerShell comes with? Its own help link is the
	# marker. A prompt anybody has written, or that oh-my-posh or starship
	# installed, won't have it. Only the stock one is replaced.
	$__SilkTermStock = (-not $function:prompt) -or ($function:prompt.ToString() -match 'LinkID=225750')

	# Everything below builds the prompt. It's worked out once, at load, since
	# none of it changes while the session runs, and the prompt is drawn after
	# every command.
	$global:__SilkTermGit = (Get-Command git -CommandType Application -ErrorAction Ignore | Select-Object -First 1).Source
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

	# Names come from a repository and could have an escape sequence in them, so
	# control characters are taken out.
	function global:__SilkTermPaint {
		param([string]$Code, [string]$Text)
		"$([char]27)[${Code}m$($Text -creplace '\p{Cc}', '')$([char]27)[0m"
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

	# The folder a path leads to once its links are followed, as git sees it. .NET
	# works out a .. from the text alone, so from a link, ../.git would be beside
	# the link. Windows does that too, so this is only for the other systems.
	function global:__SilkTermRealPath {
		param([string]$Path)
		$real = '/'
		$left = New-Object Collections.Generic.List[string]
		$left.AddRange($Path.Split([char]'/'))
		for ($hops = 0; $left.Count -and $hops -lt 1000; $hops++) {
			$name = $left[0]
			$left.RemoveAt(0)
			if ($name -cmatch '\A\.?\z') { continue }
			if ($name -cmatch '\A\.\.\z') { $real = [IO.Path]::GetFullPath([IO.Path]::Combine($real, '..')); continue }
			$next = [IO.Path]::Combine($real, $name)
			$target = ([IO.DirectoryInfo]$next).LinkTarget
			if (-not $target) { $real = $next; continue }
			if ($target[0] -eq '/') { $real = '/' }
			$left.InsertRange(0, $target.Split([char]'/'))
		}
		$real
	}

	# The top of the working tree this directory is in, or $null. Walking up for
	# a .git entry costs a few file tests, but asking git costs a process, on
	# every prompt, in every directory that isn't a repository.
	function global:__SilkTermRepoRoot {
		param([string]$Start)
		$ErrorActionPreference = 'Continue'
		$ceilings = "$env:GIT_CEILING_DIRECTORIES" -split [IO.Path]::PathSeparator
		$dir = if ($IsWindows -eq $false) { __SilkTermRealPath $Start } else { $Start }
		$hops = 0
		while ($dir) {
			$git = Join-Path $dir '.git'
			if ((Test-Path -LiteralPath $git -PathType Leaf) -or (Test-Path -LiteralPath (Join-Path $git 'HEAD'))) { return $dir }
			# Git doesn't look above a bare repository, and the inside of a .git
			# folder counts as one.
			if ((Test-Path -LiteralPath (Join-Path $dir 'HEAD')) -and (Test-Path -LiteralPath (Join-Path $dir 'objects')) -and (Test-Path -LiteralPath (Join-Path $dir 'refs'))) { return $null }
			$parent = Split-Path -Parent $dir
			# Git goes up from where a link leads. Off Windows they're already resolved.
			$item = Get-Item -LiteralPath $dir -Force -ErrorAction Ignore
			if ($item.LinkType) {
				$target = [string]@($item.Target)[0]
				if (-not $parent -or ++$hops -gt 40 -or -not (__SilkTermIsLocal $target)) { return $null }
				$dir = [IO.Path]::GetFullPath([IO.Path]::Combine($parent, $target))
				continue
			}
			if (-not $parent -or $parent -eq $dir -or $ceilings -contains $parent) { return $null }
			$dir = $parent
		}
		return $null
	}

	# Is this a plain path on this computer? It says what's allowed rather than
	# what isn't, since Windows has more ways to name a server than anyone can
	# list. A server could answer git status with another config than the one
	# checked here. So a path has to be relative, or start with one slash, a drive
	# letter and a slash, or a tilde. A name in it can't have any character that
	# Windows doesn't allow.
	function global:__SilkTermIsLocal {
		param([string]$Path)
		$Path -cmatch '^(?:[A-Za-z]:(?=[/\\]))?[/\\]?(?:[^/\\:?*"<>|\x00-\x1f\x7f]+(?:[/\\]|\z))+\z'
	}

	# One of git's own small files, or nothing. A pipe has no length, and reading one
	# could wait forever. A byte-order mark stays in, since git doesn't skip it.
	function global:__SilkTermReadSmall {
		param([string]$File)
		$item = Get-Item -LiteralPath $File -Force -ErrorAction Ignore
		if (-not $item -or $item.LinkType -eq 'SymbolicLink' -or $item.Length -lt 1 -or $item.Length -gt 4096) { return '' }
		try { [Text.Encoding]::UTF8.GetString([IO.File]::ReadAllBytes($File)) } catch { '' }
	}

	# The path in a file, after $Lead, or $null if it isn't a local one. Like git,
	# it takes the whole file, without the line breaks at the end.
	function global:__SilkTermReadPath {
		param([string]$File, [string]$Lead = '')
		$text = (__SilkTermReadSmall $File) -replace '[\r\n]+\z', ''
		if (-not $text.StartsWith($Lead, [StringComparison]::Ordinal)) { return }
		$text = $text.Substring($Lead.Length)
		if (__SilkTermIsLocal $text) { $text }
	}

	# A file's text, or an empty string if there isn't a file. $null means git
	# shouldn't read it either, since a pipe could keep it waiting, and a link on
	# Windows can name a server. A file over 1 MB, or with a null in it, isn't a config.
	function global:__SilkTermReadFile {
		param([string]$File)
		$info = [IO.FileInfo]$File
		if ($info.Exists -and $info.Attributes -band [IO.FileAttributes]::ReparsePoint -and (Get-Item -LiteralPath $File -Force -ErrorAction Ignore).LinkType) {
			if ($IsWindows -ne $false) { return $null }
			$info = [IO.FileInfo](__SilkTermRealPath $File)
		}
		if (-not $info.Exists) { if ([IO.Directory]::Exists($info.FullName)) { return $null } else { return '' } }
		if ($info.Length -gt 1MB) { return $null }
		# A pipe has no length. Its UnixMode can look like a file's, as in 7.6.6.
		if ($info.Length -eq 0 -and $IsWindows -eq $false -and "$((Get-Item -LiteralPath $info.FullName -Force -ErrorAction Ignore).UnixStat.ItemType)" -cne 'File') { return $null }
		try { $bytes = [IO.File]::ReadAllBytes($info.FullName) } catch { return $null }
		if ($bytes.Length -gt 1MB -or [Array]::IndexOf($bytes, [byte]0) -ge 0) { return $null }
		[Text.Encoding]::UTF8.GetString($bytes)
	}

	# The path git would open for $Path, named in a file in $Folder, or $null if it
	# isn't a local one.
	function global:__SilkTermFullPath {
		param([string]$Path, [string]$Folder)
		# Invalid text was decoded to U+FFFD, so this would be some other path
		if (-not (__SilkTermIsLocal $Path) -or $Path.Contains([string][char]0xFFFD)) { return }
		if ($Path -cmatch '\A~[/\\]') { $Path = [IO.Path]::Combine($(if ($env:HOME) { $env:HOME } else { $HOME }), $Path.Substring(2)) }
		elseif ($Path -cmatch '\A(?:~|%\(prefix\))') { return }
		# Windows would use the drive the shell started on
		elseif ($IsWindows -ne $false -and $Path -cmatch '\A[/\\]') { $Path = $Folder.Substring(0, 2) + $Path }
		$Path = [IO.Path]::Combine($Folder, $Path)
		if ($IsWindows -eq $false) { __SilkTermRealPath $Path } else { $Path }
	}

	# Can git read this config without going to a server? Each new git acts on more
	# of the settings, some as soon as it reads them, so this goes by what a value
	# looks like rather than by a list of names. A server's path has 2 slashes in a
	# row, whatever is put in front of it. An included file can't have an include of
	# its own, and no line or value can be over 4096 characters.
	function global:__SilkTermConfigOk {
		param([string]$Root, [string]$File, [switch]$Included)
		$text = __SilkTermReadFile $File
		if ($null -eq $text -or $text -cmatch '(?m)^[^\n]{4097}') { return $false }
		# Most configs don't have anything to look into, and then this doesn't need a
		# process. The slashes can also be split up, by quotes or a backslash. Both
		# cases are written out, since the capital of an i isn't I in every language.
		if ($text -cnotmatch '(?m)\\|/["?]|\[[Ii][Nn][Cc][Ll][Uu][Dd][Ee]|^(?!\turl = )[^\n]*//') { return $true }
		# Git takes the quotes out. Without a GIT_DIR that points nowhere, it would
		# read this repository's config on its own, includes and all.
		$dir = $env:GIT_DIR
		try {
			$env:GIT_DIR = '/dev/null'
			$code, $list, $null = __SilkTermRunGit $Root ('--no-pager config -z -f "{0}" --no-includes --list' -f ($File -replace '(\\*)"', '$1$1\"'))
		}
		finally { $env:GIT_DIR = $dir }
		if ($code -ne 0) { return $false }
		foreach ($item in "$list".TrimEnd([char]0).Split([char]0)) {
			if ($item.Length -gt 4096 -or (& $isLate)) { return $false }
			$name, $value = $item -split "`n", 2
			if ($name -cmatch '\Ainclude(?:if\..*)?\.path\z') {
				# The condition about a remote's address only compares it
				if ($Included -or $name -cmatch '\Aincludeif\.(?!hasconfig:).*[/\\][/\\?]') { return $false }
				$path = __SilkTermFullPath $value (Split-Path -Parent $File)
				if (-not $path -or -not (__SilkTermConfigOk $Root $path -Included)) { return $false }
				continue
			}
			# Only for a fetch, or only text
			if ($name -cmatch '\A(?:branch|alias)\.|\.(?:push)?url\z') { continue }
			# An extension changes how git reads the rest, so not even a web address
			if ($name -cnotmatch '\Aextensions\.') { $value = $value -creplace '\A(?:https?|ssh|git)://', '' }
			if ($value -cmatch '[/\\][/\\?]') { return $false }
		}
		$true
	}

	# Looks at each file git would open on its own, before any git call that knows
	# of the repository. False if there's something in one that git shouldn't see.
	function global:__SilkTermFilesOk {
		param([string]$Root, [string]$GitDir, [string]$Common)
		$clock = [Diagnostics.Stopwatch]::StartNew()
		# __SilkTermConfigOk calls this too, so the limit is for all the files together
		$isLate = { if ($clock.ElapsedMilliseconds -gt 1500) { $global:__SilkTermLate = @{ Root = $Root; Time = [DateTime]::UtcNow }; $true } }
		# Git LFS has git read .lfsconfig, with what it includes.
		foreach ($file in [IO.Path]::Combine($Common, 'config'), [IO.Path]::Combine($GitDir, 'config.worktree'), [IO.Path]::Combine($Root, '.lfsconfig')) {
			if (-not (__SilkTermConfigOk $Root $file)) { return $false }
		}
		# Folders with more of the repository's objects
		$objects = [IO.Path]::Combine($Common, 'objects')
		$text = __SilkTermReadFile ([IO.Path]::Combine($objects, 'info', 'alternates'))
		if ($null -eq $text) { return $false }
		if (-not $text) { return $true }
		foreach ($line in $text.Split([char]10)) {
			if ($line -cmatch '\A(?:#|\z)') { continue }
			$path = __SilkTermFullPath ($line -creplace '\A(?=~|%\(prefix\))', './') $objects
			if (-not $path -or (& $isLate)) { return $false }
			$more = [IO.Path]::Combine($path, 'info', 'alternates')
			if ([IO.File]::Exists($more) -or [IO.Directory]::Exists($more)) { return $false }
		}
		$true
	}

	# The folder the repository's config is in, or $null if a path on the way there
	# isn't on this computer. Git is told which folder it is, so it doesn't look
	# for a commondir itself and find one that was missed here.
	function global:__SilkTermCommonDir {
		param([string]$Root)
		# Of the folders the user picked, only the start can name a server.
		foreach ($dir in $Root, $env:GIT_DIR, $env:GIT_COMMON_DIR) {
			if ($dir -and -not (__SilkTermIsLocal ($dir -replace '^([\s\S]{1,3})[\s\S]*', '$1x'))) { return }
		}
		$gitDir = [IO.Path]::Combine($Root, $(if ($env:GIT_DIR) { $env:GIT_DIR } else { '.git' }))
		# Test-Path takes a few ms each
		if ([IO.File]::Exists($gitDir)) {
			$named = __SilkTermReadPath $gitDir 'gitdir: '
			if (-not $named) { return }
			$gitDir = [IO.Path]::Combine((Split-Path -Parent $gitDir), $named)
			if ($IsWindows -eq $false -and $gitDir.Contains('..')) { $gitDir = __SilkTermRealPath $gitDir }
		}
		$common = $gitDir
		$file = [IO.Path]::Combine($gitDir, 'commondir')
		if ($env:GIT_COMMON_DIR) { $common = [IO.Path]::Combine($Root, $env:GIT_COMMON_DIR) }
		elseif ([IO.File]::Exists($file)) {
			$named = __SilkTermReadPath $file
			if (-not $named) { return }
			$common = [IO.Path]::Combine($gitDir, $named)
			if ($IsWindows -eq $false -and $common.Contains('..')) { $common = __SilkTermRealPath $common }
		}
		if (__SilkTermFilesOk $Root $gitDir $common) { $common }
	}

	# Runs git at the top of the work tree, and returns its exit code, output, and
	# errors. PowerShell's own way to run it takes a carriage return for the end of
	# a line, so part of a name in a config could pass for a setting. A pipe where
	# git wants a file would keep it waiting for good, so it has a time limit. After
	# that, this repository isn't asked again for a minute.
	function global:__SilkTermRunGit {
		param([string]$Root, [string]$Options, [int]$Seconds = 2)
		$start = New-Object Diagnostics.ProcessStartInfo $global:__SilkTermGit, $Options
		$start.WorkingDirectory = $Root
		$start.UseShellExecute = $false
		$start.RedirectStandardOutput = $true
		$start.RedirectStandardError = $true
		$start.StandardOutputEncoding = New-Object Text.UTF8Encoding $false
		try { $run = [Diagnostics.Process]::Start($start) } catch { return -1 }
		$text = $run.StandardOutput.ReadToEndAsync()
		$errors = $run.StandardError.ReadToEndAsync()
		if ($run.WaitForExit(1000 * $Seconds) -and [Threading.Tasks.Task]::WaitAll([Threading.Tasks.Task[]]@($text, $errors), 1000)) { $run.ExitCode, $text.Result, $errors.Result }
		else {
			$global:__SilkTermLate = @{ Root = $Root; Time = [DateTime]::UtcNow }
			# On Windows the first git can be one that only starts the real one, and
			# git can start git-lfs. Before 7, only taskkill ends those too.
			try {
				if ($PSVersionTable.PSVersion.Major -ge 7) { $run.Kill($true) }
				elseif ($IsWindows -ne $false) {
					$start = New-Object Diagnostics.ProcessStartInfo ([IO.Path]::Combine([Environment]::SystemDirectory, 'taskkill.exe')), "/F /T /PID $($run.Id)"
					$start.UseShellExecute = $false
					$start.RedirectStandardOutput = $true
					$start.RedirectStandardError = $true
					$end = [Diagnostics.Process]::Start($start)
					$null = $end.WaitForExit(2000)
					$end.Dispose()
				}
			}
			catch { }
			try { $run.Kill() } catch { }
			-1
		}
		$run.Dispose()
	}

	# Options that keep git status from running any command the repository's own
	# config names, just from a cd into it. Returns nothing if there's one that
	# can't be turned off.
	function global:__SilkTermGitSafe {
		param([string]$Root)
		$keys = '"^(filter\.|lfs\.(storage$|extension\.)|core\.bare$|extensions\.partialclone$|remote\..*\.(promisor|partialclonefilter)$)"'
		$code, $scan, $trace = __SilkTermRunGit $Root "config -z --show-scope --get-regexp $keys"
		# Git before 2.26 can't say whose setting it is, so there every filter counts
		# as the repository's.
		$step = 2
		if ($code -eq 129) {
			$step = 1
			$code, $scan, $trace = __SilkTermRunGit $Root "config -z --get-regexp $keys"
		}
		if ($code -notin 0, 1) { return }
		$git = [IO.Path]::Combine($Root, '.git')
		# Git goes up to a parent repository when it doesn't accept this one, and the
		# parent wasn't checked. Its trace shows which one it took. It never goes up
		# from a .git file.
		if (-not $env:GIT_DIR -and -not [IO.File]::Exists($git) -and ($trace -csplit ' setup: git_dir: ', 2)[1] -cnotmatch '\A\.git\r?\n') { return }
		$names = New-Object Collections.Generic.HashSet[string]
		$lfs = $false
		$skipLfs = $false
		$partial = $false
		# There's a null after each scope and each setting, and a line break between a
		# name and its value. Anything that isn't one of the settings asked for, from
		# start to end, means no git part.
		$fields = "$scan".Split([char]0)
		for ($i = $step - 1; $i -lt $fields.Count - 1; $i += $step) {
			$scope = if ($step -eq 2) { $fields[$i - 1] } else { 'local' }
			$item = $fields[$i]
			if ($scope -cnotmatch '\A(?:system|global|command|local|worktree)\z') { return }
			$trusted = $scope -cnotmatch '\A(?:local|worktree)\z'
			if ($item -cmatch '\Alfs\.') { $skipLfs = $true }
			elseif ($item -cmatch '\Afilter\.lfs\.[a-z0-9-]+(?:\n|\z)') { $lfs = $true }
			elseif ($item -cmatch '\A(?:extensions\.partialclone|remote\.[^\n]*\.(?:promisor|partialclonefilter))(?:\n|\z)') { $partial = $true }
			elseif ($trusted) { continue }
			# Only the name is used, never the value. Windows limits how long a command
			# can be, so there's a limit of 50 names, and of 100 letters in each.
			elseif ($item -cmatch '\Afilter\.([A-Za-z0-9._/+-]{1,100})\.[a-z0-9-]+(?:\n|\z)') {
				$null = $names.Add($Matches[1])
				if ($names.Count -gt 50) { return }
			}
			elseif ($item -cmatch '\Acore\.bare\n(?i:false|no|off|0|)\z') { continue }
			elseif ($item -cmatch '\Acore\.bare(?:\n|\z)') {
				# A bare repository doesn't have files to show, but a work tree added to
				# one does.
				if (-not [IO.File]::Exists($git) -or "$(Get-Content -LiteralPath $git -TotalCount 1)" -notmatch '[/\\]worktrees[/\\]') { return }
			}
			else { return }
		}
		# A search for renames can read files a partial clone doesn't have.
		$options = '--no-optional-locks -c core.fsmonitor=false -c status.renames=false'
		# Git before 2.45 may not heed GIT_NO_LAZY_FETCH, and GIT_ALLOW_PROTOCOL
		# doesn't stop a credential helper. That git doesn't know this option either,
		# so it quits with an error.
		if ($partial) { $options += ' --no-lazy-fetch' }
		foreach ($name in $names) { $options += " -c filter.$name.clean= -c filter.$name.process= -c filter.$name.required=false" }
		# Git LFS runs any extension the config names, so it gets its standard
		# commands and doesn't see the config. Then it can't know of an extension or a
		# storage folder set up on purpose either, and would store a second copy of
		# the file, so it's turned off for those.
		if ($lfs -or $skipLfs) {
			$clean, $process = if ($skipLfs) { '', '' } else { 'GIT_CONFIG=/dev/null git-lfs clean -- %f', 'GIT_CONFIG=/dev/null git-lfs filter-process' }
			$options += " -c `"filter.lfs.clean=$clean`" -c `"filter.lfs.process=$process`" -c filter.lfs.required=false"
		}
		$options
	}

	# Branch, clean, and in step with the upstream, from one call. The v2 format
	# gives all 3. The branch header lines start with #, and any other line is a
	# change, such as a modified file or an untracked one.
	function global:__SilkTermGitState {
		param([string]$Root)
		if ($global:__SilkTermLate -and $global:__SilkTermLate.Root -ceq $Root -and [Math]::Abs(([DateTime]::UtcNow - $global:__SilkTermLate.Time).TotalSeconds) -lt 60) { return $null }
		$prev = $ErrorActionPreference
		$ErrorActionPreference = 'Continue'
		# A partial clone fetches what it lacks with a command its config can name.
		# GIT_NO_LAZY_FETCH and GIT_ALLOW_PROTOCOL turn that off. A submodule has a
		# config of its own, so git doesn't look inside for edits. Only git config
		# heeds GIT_CONFIG, so it would list another file's settings. The trace shows
		# which repository git took. In any locale but C, a Mac's git leaves a filter
		# out of the list when its name isn't valid text, and git status still runs it.
		# Both calls start at the top, with that as the work tree whatever
		# core.worktree says. Git status goes there before it reads the config and
		# git config doesn't, and an include can depend on the folder or on the
		# environment. Without this, one could see a command that the other didn't.
		$keep = $env:GIT_CONFIG, $env:GIT_NO_LAZY_FETCH, $env:GIT_ALLOW_PROTOCOL, $env:GIT_COMMON_DIR, $env:GIT_WORK_TREE, $env:GIT_TRACE_SETUP, $env:LC_ALL
		try {
			$env:GIT_CONFIG, $env:GIT_NO_LAZY_FETCH, $env:GIT_ALLOW_PROTOCOL, $env:GIT_WORK_TREE, $env:GIT_TRACE_SETUP, $env:LC_ALL = $null, '1', 'none', $Root, '1', 'C'
			$common = __SilkTermCommonDir $Root
			if (-not $common) { return $null }
			$env:GIT_COMMON_DIR = $common
			$safe = __SilkTermGitSafe $Root
			if (-not $safe) { return $null }
			$lines = @(__SilkTermRunGit $Root "$safe status --porcelain=v2 --branch --ignore-submodules=dirty" 5)[1]
			if (-not $lines) { return $null }
			$branch = ''
			$ab = $null
			$clean = $true
			foreach ($line in $lines.TrimEnd().Split([char]10)) {
				if ($line.StartsWith('# branch.head ')) { $branch = ($line -split ' ', 3)[2] }
				elseif ($line.StartsWith('# branch.ab ')) { $ab = ($line -split ' ', 3)[2] }
				elseif (-not $line.StartsWith('#')) { $clean = $false; break }
			}
			if (-not $branch) { return $null }
			# The remote the branch tracks, else origin, else the first one. It's fine
			# if there isn't one. It's looked up once per branch rather than at every
			# prompt, and again once the branch gains an upstream, since that can name
			# a different remote.
			$key = "$Root`n$branch`n$($null -ne $ab)"
			if (-not $global:__SilkTermRemotes.ContainsKey($key)) {
				# A remote's name is case-sensitive to git, so Origin isn't origin.
				$urls = New-Object 'Collections.Generic.SortedDictionary[string,string]' ([StringComparer]::Ordinal)
				$remote = ''
				$code, $list, $null = __SilkTermRunGit $Root 'config -z --get-regexp "^(branch\..*\.remote|remote\..*\.url)$"'
				foreach ($item in "$list".Split([char]0)) {
					$name, $value = $item -split "`n", 2
					if ($name -ceq "branch.$branch.remote") { $remote = $value }
					elseif ($name -cmatch '\Aremote\.([\s\S]*)\.url\z') { $urls[$Matches[1]] = $value }
				}
				if (-not $remote -or $remote -ceq '.') { $remote = if ($urls.ContainsKey('origin')) { 'origin' } else { $urls.Keys | Select-Object -First 1 } }
				$url = if ($remote -and $urls.ContainsKey($remote)) { $urls[$remote] }
				if ($url) {
					# An ssh remote reads git@host:owner/repo. The part before the @ is
					# nearly always the same, so it's left off.
					$at = $url.IndexOf('@')
					if ($at -ge 0) { $url = $url.Substring($at + 1) }
				}
				if ($code -in 0, 1) { $global:__SilkTermRemotes[$key] = $url }
			}
		}
		finally {
			$env:GIT_CONFIG, $env:GIT_NO_LAZY_FETCH, $env:GIT_ALLOW_PROTOCOL, $env:GIT_COMMON_DIR, $env:GIT_WORK_TREE, $env:GIT_TRACE_SETUP, $env:LC_ALL = $keep
			$ErrorActionPreference = $prev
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
		@{ Branch = $branch; Clean = $clean; Synced = $level; Ahead = $ahead; Behind = $behind; Remote = $global:__SilkTermRemotes[$key] }
	}

	function global:__SilkTermPrompt {
		$dec = if ($global:__SilkTermAdmin) { '#' } else { '>' }
		$dec = $dec * ($NestedPromptLevel + 1)
		$dir = "$($ExecutionContext.SessionState.Path.CurrentLocation)"
		# An ordinary prompt, for anyone who wants one back for a session.
		if ($env:X9PS1_STANDARD -eq '1') { return "PS $($dir -creplace '\p{Cc}', '')$dec " }
		$home_ = $HOME
		if ($home_ -and $dir.StartsWith($home_, [StringComparison]::OrdinalIgnoreCase)) {
			$dir = '~' + $dir.Substring($home_.Length)
		}
		$v = $PSVersionTable.PSVersion
		$git = $null
		if ($global:__SilkTermGit -and $PWD.Provider.Name -eq 'FileSystem') {
			# Even a caught error goes into $Error, so the user's own list is put back
			$errors = $global:Error.ToArray()
			try {
				$root = __SilkTermRepoRoot $PWD.ProviderPath
				if ($root) { $git = __SilkTermGitState $root }
			}
			finally {
				$global:Error.Clear()
				$global:Error.AddRange($errors)
			}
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
			# theme's own colors can be too close to each other. They have to match here,
			# in x9ps1-git, and in SilkTerm's copy of it. Only a color given to a host by
			# name can differ.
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
~~~

The guard on the first line keeps it out of your way. It reports only in an interactive console session whose output isn't redirected, so `pwsh -File build.ps1 > log.txt` gets a clean log rather than escape sequences in it.

## bash

There's nothing to set up, since bash changes its own process's directory, and SilkTerm can ask the operating system. Add this to `~/.bashrc` only if you want a pane behind `ssh`, `sudo -i`, or a container to report as well:

~~~bash
PROMPT_COMMAND='printf "\033]7;file://%s%s\033\\" "$HOSTNAME" "$PWD"'
~~~

Many distributions already do this for you. Debian and Fedora include `/etc/profile.d/vte.sh`, which emits the same sequence. Check with `echo "$PROMPT_COMMAND"` before adding a second one.

Paths with characters that need escaping in a URL are supposed to be percent-encoded. SilkTerm reads them either way, so the one-liner above is enough here. Encode if you also use a terminal that is stricter about it.

### A git-aware bash prompt

This is separate, and it's the only other setup SilkTerm does for a shell. It's off until "Use git-aware Bash prompt" is checked on the Shell tab of Settings, or `shell.bash_prompt: true` is set in the config. Then a bash pane gets a prompt that shows the branch you're on, whether the working tree is clean, and how far ahead or behind its tracking branch it is. It's updated after every command, and stays out of the way in a directory that isn't a git project.

It isn't an install:

- Nothing is written into `.bashrc` or any other file of yours. The prompt is handed to the pane as `PROMPT_COMMAND` in its environment.

- The script is sourced into the pane's shell once, which defines a few `fX9ps1Git_` functions and nothing else. Outside a git project a prompt then doesn't start any process, and inside one it runs git twice, or 3 times if the repository's config includes another file or has a Windows path in it. It turns off the same commands from a downloaded repository's config as the PowerShell prompt above, and leaves the git part out for the same reasons.

- It sets `PS1` before every prompt, so it replaces a `PS1` set in `.bashrc`. If you set `PROMPT_COMMAND` yourself, directly or through starship, oh-my-posh, or `/etc/profile.d/vte.sh`, yours runs instead and you won't see this one.

- It's for bash panes only, and only ones SilkTerm started. A shell you `ssh` into, or a `sudo -i`, keeps whatever prompt it has.

- `X9PS1_STANDARD=1` in a pane puts the ordinary Debian-style prompt back for that session.

- It's drawn as colored blocks joined by arrows, unless "Git-aware prompt style" on the Shell tab is set to Plain, or `shell.prompt_style: plain` is in the config. The branch block is green when everything is committed, and red when it isn't.

Clear the checkbox again, or set `shell.bash_prompt: false`, to switch it off. The script itself is written beside the config as `x9ps1-git`, and is a copy of [x9ps1-git](https://github.com/jim-collier/x9ps1-git) (MIT). It can be used on its own from a `PATH` directory if you want it in every terminal rather than this one.

## zsh

It's the same as bash, and nothing is needed locally. For a remote pane, add this to `~/.zshrc`:

~~~zsh
precmd() { printf "\033]7;file://%s%s\033\\" "$HOST" "$PWD" }
~~~

## fish

There's nothing to do, since fish emits OSC 7 on its own.

## cmd.exe

There's nothing to do. `cd` changes the process's own directory, so the operating system knows where it is.

## Checking it works

`cd` somewhere, then split the pane or open a new tab. The new pane should start in the same directory. If it starts where the old pane was *launched* instead, SilkTerm isn't getting the sequence. Check that the block is in the profile that shell actually loads (`$PROFILE` prints its path), and that nothing later in the file replaces the prompt on 5.1.
