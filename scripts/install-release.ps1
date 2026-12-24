# Install the newest Kael release on Windows (no Rust needed): download, check the SHA-256,
# install.
#
#   irm https://raw.githubusercontent.com/putraridho/kael/main/scripts/install-release.ps1 | iex
#   .\install-release.ps1 [-Portable] [-Dest <folder>]
#   .\install-release.ps1 -Uninstall [-Portable] [-Dest <folder>]
#
# By default it runs the release's MSI for this Windows (64-bit or 32-bit): Kael goes to
# Program Files\Kael (Program Files\jev-code for a release from before the rename), which the MSI
# adds to PATH (Windows asks for administrator approval). The Kael MSI replaces the jev-code one.
# Update by running this script again, or by installing the newer MSI. With -Portable or -Dest,
# or when the release has no MSI, it unpacks the zip into Dest instead (default
# %USERPROFILE%\.local\bin, no administrator needed), and `kael update` (or /update inside
# kael) keeps it current.
#
# The programs are kael, kael-ask, kael-delegate-mcp, kael-chat, kael-gateway, kael-claude and kael-grep.
# The zip also carries each under its older jev-* name, as a copy, so those keep working. A
# release from before the rename (1.58 and earlier) has only the jev-* programs and the
# jev-orchestrate mod: those are installed as that release expects, and `jev-code` runs it.
#
# -Uninstall removes the MSI (asking for administrator approval) and the portable programs and
# kael-orchestrate mod. With -Portable or -Dest it removes only the portable copy there. Your
# settings, API key, sessions and audit log are left alone.
param([string]$Dest, [switch]$Portable, [switch]$Uninstall)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$repo = 'putraridho/kael'
if ($Dest) { $Portable = $true } else { $Dest = Join-Path $env:USERPROFILE '.local\bin' }

$dataRoot = if ($env:XDG_DATA_HOME) { $env:XDG_DATA_HOME } else { Join-Path $env:USERPROFILE '.local\share' }
$mods = Join-Path $dataRoot 'kael\mods'
$oldMods = Join-Path $dataRoot 'jev-router\mods'
# kael.exe last, so it is replaced last; then the older names, which only some releases carry.
$programFiles = 'kael-ask.exe', 'kael-delegate-mcp.exe', 'kael-chat.exe', 'kael-gateway.exe', 'kael-claude.ps1', 'kael-claude.cmd', 'kael-grep.exe', 'kael.exe'
$oldFiles = 'jev-ask.exe', 'jev-delegate-mcp.exe', 'jev-chat.exe', 'jev-gateway.exe', 'jev-claude.ps1', 'jev-claude.cmd', 'jev-grep.exe', 'jev-code.exe'
$portableFiles = $programFiles + $oldFiles

# The Kael MSI entries Windows lists for this machine and user, and the jev-code ones from
# before the rename.
function Get-KaelEntries {
    $keys = @(
        'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*',
        'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*',
        'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*'
    )
    Get-ItemProperty $keys -ErrorAction SilentlyContinue | Where-Object { $_.DisplayName -in 'Kael', 'jev-code' }
}

if ($Uninstall) {
    Stop-Process -Name 'kael-gateway', 'jev-gateway' -ErrorAction SilentlyContinue
    $status = 0
    if (-not $Portable) {
        foreach ($entry in Get-KaelEntries) {
            try {
                if ($entry.WindowsInstaller -eq 1) {
                    $p = Start-Process msiexec.exe -ArgumentList '/x', $entry.PSChildName, '/quiet', '/norestart' -Wait -PassThru
                    if ($p.ExitCode -ne 0 -and $p.ExitCode -ne 3010) { throw "msiexec exited with $($p.ExitCode)" }
                    Write-Host "uninstalled the $($entry.DisplayName) MSI"
                } else {
                    Write-Host "$($entry.DisplayName) is registered with this uninstaller; run it to remove that copy: $($entry.UninstallString)"
                }
            } catch {
                Write-Warning "could not uninstall $($entry.DisplayName): $_"
                $status = 1
            }
        }
    }
    foreach ($f in $portableFiles) {
        foreach ($name in @($f, ".${f}.new", ".${f}.old")) {
            Remove-Item (Join-Path $Dest $name) -Force -ErrorAction SilentlyContinue
        }
    }
    foreach ($m in @((Join-Path $mods 'kael-orchestrate'), (Join-Path $mods 'kael-orchestrate.new'), (Join-Path $oldMods 'jev-orchestrate'), (Join-Path $oldMods 'jev-orchestrate.new'))) {
        Remove-Item $m -Recurse -Force -ErrorAction SilentlyContinue
    }
    Write-Host "removed the portable Kael programs from $Dest and the kael-orchestrate mod from $mods"
    Write-Host "kept your settings, API key, sessions and audit log ($env:USERPROFILE\.kael.env and $env:USERPROFILE\.local\state\kael, or the older .jev-router.env and state\jev-router)"
    exit $status
}

# 32-bit PowerShell on 64-bit Windows reports x86 and names the real architecture separately.
$arch = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
$platform = switch ($arch) {
    'AMD64' { 'windows-x86_64' }
    'x86' { 'windows-i686' }
    # Windows 11 on ARM runs x64 programs.
    'ARM64' { 'windows-x86_64' }
    default { throw "no prebuilt Kael for Windows $arch" }
}
$latest = Invoke-RestMethod -Uri "https://api.github.com/repos/$repo/releases/latest" -Headers @{ 'User-Agent' = 'kael-installer' }
$tag = $latest.tag_name
if ($tag -notmatch '^v[0-9][0-9A-Za-z.+-]*$') { throw "could not find the newest release of $repo" }
$base = "https://github.com/$repo/releases/download/$tag"
$assets = @($latest.assets | ForEach-Object { $_.name })
# A release's files are named kael-*; one from before the rename named them jev-code-*.
$name = "kael-$tag-$platform"
if (-not ($assets -contains "$name.zip")) { $name = "jev-code-$tag-$platform" }
$work = Join-Path ([System.IO.Path]::GetTempPath()) ("jev-install-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null

# Download a release file and its .sha256 into $work, check it, and return its path.
function Get-Verified([string]$file) {
    $path = Join-Path $work $file
    Invoke-WebRequest -Uri "$base/$file" -OutFile $path -UseBasicParsing
    Invoke-WebRequest -Uri "$base/$file.sha256" -OutFile "$path.sha256" -UseBasicParsing
    $want = ((Get-Content "$path.sha256" -Raw).Trim() -split '\s+')[0].ToLowerInvariant()
    $got = (Get-FileHash -Algorithm SHA256 $path).Hash.ToLowerInvariant()
    if ($want -ne $got) { throw "checksum mismatch for $file (expected $want, got $got); nothing was installed" }
    return $path
}

try {
    if (-not $Portable -and $assets -contains "$name.msi" -and $assets -contains "$name.msi.sha256") {
        Write-Host "downloading Kael $tag for $platform (.msi)"
        $msi = Get-Verified "$name.msi"
        Stop-Process -Name 'kael-gateway', 'jev-gateway' -ErrorAction SilentlyContinue
        $p = Start-Process msiexec.exe -ArgumentList '/i', "`"$msi`"", '/passive', '/norestart' -Wait -PassThru
        # 3010: installed, a restart finishes it.
        if ($p.ExitCode -eq 1602) { throw 'the installation was cancelled; nothing was installed' }
        if ($p.ExitCode -ne 0 -and $p.ExitCode -ne 3010) {
            throw "the MSI failed (msiexec exit code $($p.ExitCode)); run again with -Portable to install without administrator rights"
        }
        $dir = if ($platform -eq 'windows-i686' -and ${env:ProgramFiles(x86)}) { ${env:ProgramFiles(x86)} } else { $env:ProgramFiles }
        $folder = if (Test-Path (Join-Path $dir 'Kael')) { 'Kael' } else { 'jev-code' }
        $command = if (Test-Path (Join-Path $dir "$folder\kael.exe")) { 'kael' } else { 'jev-code' }
        Write-Host "installed Kael $tag in $dir\$folder and added it to PATH (open a new terminal to use it)"
        # An earlier zip install would shadow the MSI's copy of the mod (kael-claude looks there first).
        $dataRoot = if ($env:XDG_DATA_HOME) { $env:XDG_DATA_HOME } else { Join-Path $env:USERPROFILE '.local\share' }
        foreach ($oldMod in @((Join-Path $mods 'kael-orchestrate'), (Join-Path $oldMods 'jev-orchestrate'))) {
            if (Test-Path $oldMod) { Remove-Item $oldMod -Recurse -Force; Write-Host "removed the older mod copy in $oldMod" }
        }
        $old = @('kael.exe', 'jev-code.exe') | ForEach-Object { Join-Path $env:USERPROFILE ".local\bin\$_" } | Where-Object { Test-Path $_ } | Select-Object -First 1
        if ($old) {
            Write-Host "note: an older portable copy is in $(Split-Path $old) and may come first on PATH; remove it with -Uninstall -Portable to use the installed one"
        }
        Write-Host "next: run $command (it asks once for a Jev key, which is optional; $command key adds or changes it later), or $command doctor to check the setup"
        return
    }
    if (-not $Portable) { Write-Host "note: release $tag has no MSI for $platform; using the portable zip" }

    Write-Host "downloading Kael $tag for $platform"
    $zip = Get-Verified "$name.zip"
    Expand-Archive -Path $zip -DestinationPath $work
    New-Item -ItemType Directory -Force -Path $Dest | Out-Null
    # A release from before the rename carries only the older names; a newer program it does
    # not replace is moved aside, so `kael` does not run something newer than this release.
    $beforeRename = -not (Test-Path (Join-Path $work "$name\kael.exe") -PathType Leaf)
    $installing = @()
    if (-not $beforeRename) {
        $installing = @($programFiles | Where-Object { Test-Path (Join-Path $work "$name\$_") -PathType Leaf })
    }
    $carried = @($oldFiles | Where-Object { Test-Path (Join-Path $work "$name\$_") -PathType Leaf })
    if ($beforeRename) {
        foreach ($f in $programFiles) {
            $target = Join-Path $Dest $f
            if (Test-Path $target) { Move-Item $target (Join-Path $Dest ".$f.old") -Force -ErrorAction SilentlyContinue }
        }
    }
    foreach ($f in $installing + $carried) {
        $target = Join-Path $Dest $f
        $staged = Join-Path $Dest ".$f.new"
        $aside = Join-Path $Dest ".$f.old"
        Copy-Item (Join-Path $work "$name\$f") $staged -Force
        # A running program's file can be renamed but not overwritten.
        if (Test-Path $aside) { Remove-Item $aside -Force -ErrorAction SilentlyContinue }
        if (Test-Path $target) { Move-Item $target $aside -Force }
        Move-Item $staged $target -Force
    }
    # An older name the release no longer carries would be a stale copy: move it aside.
    foreach ($f in $oldFiles | Where-Object { $carried -notcontains $_ }) {
        $target = Join-Path $Dest $f
        if (Test-Path $target) { Move-Item $target (Join-Path $Dest ".$f.old") -Force -ErrorAction SilentlyContinue }
    }
    if ($beforeRename) {
        New-Item -ItemType Directory -Force -Path $oldMods | Out-Null
        $mod = Join-Path $oldMods 'jev-orchestrate'
        if (Test-Path $mod) { Remove-Item $mod -Recurse -Force }
        Copy-Item (Join-Path $work "$name\mods\jev-orchestrate") $mod -Recurse
        Remove-Item (Join-Path $mods 'kael-orchestrate') -Recurse -Force -ErrorAction SilentlyContinue
        $command = 'jev-code'
        Write-Host "installed $tag in $Dest (from before the rename: its programs are jev-code, jev-claude and the rest), and the jev-orchestrate mod in $oldMods"
    } else {
        New-Item -ItemType Directory -Force -Path $mods | Out-Null
        $mod = Join-Path $mods 'kael-orchestrate'
        if (Test-Path $mod) { Remove-Item $mod -Recurse -Force }
        Copy-Item (Join-Path $work "$name\mods\kael-orchestrate") $mod -Recurse
        Remove-Item (Join-Path $oldMods 'jev-orchestrate') -Recurse -Force -ErrorAction SilentlyContinue
        $command = 'kael'
        Write-Host "installed Kael $tag in $Dest, and the kael-orchestrate mod in $mods"
    }
    Stop-Process -Name 'kael-gateway', 'jev-gateway' -ErrorAction SilentlyContinue
    if (($env:PATH -split ';') -notcontains $Dest) {
        Write-Host "note: $Dest is not on your PATH; add it to run $command from anywhere"
    }
    Write-Host "next: run $command (it asks once for a Jev key, which is optional; $command key adds or changes it later), or $command doctor to check the setup"
} finally {
    Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
}
