# Build the Kael MSI for one Windows platform from the zip package-release.sh wrote, and its
# checksum.
#
#   scripts/package-msi.ps1 -Tag v1.2.3 -Platform windows-x86_64|windows-i686 [-Dist dist]
#
# Needs the WiX Toolset 5 command line (`dotnet tool install --global wix --version 5.0.2`).
# Writes <Dist>\kael-<tag>-<platform>.msi and the same name + .sha256. The MSI holds exactly
# the zip's files plus a `package` file saying `msi`, so `/update` leaves the install to the MSI
# (crates/common/tui/src/app/release_update.rs). The package is described in packaging/windows/kael.wxs.
param(
    [Parameter(Mandatory = $true)][string]$Tag,
    [Parameter(Mandatory = $true)][ValidateSet('windows-x86_64', 'windows-i686')][string]$Platform,
    [string]$Dist = 'dist'
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$Dist = (Resolve-Path $Dist).Path
$name = "kael-$Tag-$Platform"
$zip = Join-Path $Dist "$name.zip"
if (-not (Test-Path $zip)) { throw "no $zip; run scripts/package-release.sh first" }
# MSI versions are three numbers; a pre-release suffix is dropped.
if ($Tag -notmatch '^v(\d+)\.(\d+)\.(\d+)') { throw "tag $Tag is not vX.Y.Z" }
$version = "$($Matches[1]).$($Matches[2]).$($Matches[3])"
$arch = if ($Platform -eq 'windows-x86_64') { 'x64' } else { 'x86' }

$work = Join-Path ([IO.Path]::GetTempPath()) ("kael-msi-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null
try {
    Expand-Archive -Path $zip -DestinationPath $work
    $release = Join-Path $work $name
    foreach ($doc in 'LICENSE', 'NOTICE') {
        $dst = Join-Path $release $doc
        if (-not (Test-Path $dst)) { Copy-Item (Join-Path $root $doc) $dst -Force }
    }
    Set-Content -Path (Join-Path $release 'package') -Value 'msi' -Encoding ascii -NoNewline
    $out = Join-Path $Dist "$name.msi"
    & wix build (Join-Path $root 'packaging\windows\kael.wxs') -arch $arch -d "Version=$version" `
        -bindpath "release=$release" -bindpath "icon=$(Join-Path $root 'assets\icon')" -o $out
    if ($LASTEXITCODE -ne 0) { throw "wix build failed ($LASTEXITCODE)" }
    # The debug database wix writes beside the MSI is not part of a release.
    Remove-Item (Join-Path $Dist "$name.wixpdb") -ErrorAction SilentlyContinue
    $hash = (Get-FileHash -Algorithm SHA256 $out).Hash.ToLowerInvariant()
    # The same `<hex>  <name>` line sha256sum writes, with a Unix newline.
    [IO.File]::WriteAllText("$out.sha256", "$hash  $name.msi`n")
    Get-Item $out | Format-List Name, Length
    Write-Host "wrote $out and $name.msi.sha256"
} finally {
    Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
}
