# kael-claude for Windows: the normal Claude Code interface with a "Kael" model that routes
# each turn (Sonnet, or Opus for hard and security work) through kael-gateway. Starts the gateway
# if it isn't running. Plain `claude` is unaffected. The same as scripts/kael-claude (bash),
# including looking each program up under its older jev-* name too.
$ErrorActionPreference = 'Stop'

$addr = if ($env:KAEL_GATEWAY_ADDR) { $env:KAEL_GATEWAY_ADDR } elseif ($env:JEV_GATEWAY_ADDR) { $env:JEV_GATEWAY_ADDR } else { '127.0.0.1:18780' }
$home_dir = if ($env:HOME) { $env:HOME } else { $env:USERPROFILE }
$stateRoot = if ($env:XDG_STATE_HOME) { $env:XDG_STATE_HOME } else { Join-Path $home_dir '.local\state' }
$state = Join-Path $stateRoot 'kael'
$oldState = Join-Path $stateRoot 'jev-router'
if (-not (Test-Path $state) -and (Test-Path $oldState)) { $state = $oldState }
New-Item -ItemType Directory -Force -Path $state | Out-Null

$gateway = Get-Command kael-gateway -ErrorAction SilentlyContinue
if (-not $gateway) { $gateway = Get-Command jev-gateway -ErrorAction SilentlyContinue }
$gatewayPath = if ($gateway) { $gateway.Source } else { 'kael-gateway' }
# Claude Code only answers online, so with local-only mode on it doesn't start. The gateway says why
# on its own error stream, which Windows PowerShell would turn into an error if it were read here.
if ($gateway) {
    & $gatewayPath --may-send | Out-Null
    if ($LASTEXITCODE -ne 0) {
        [Console]::Error.WriteLine('kael-claude: Claude Code was not started')
        exit 1
    }
}

$allowRemote = if ($env:KAEL_GATEWAY_ALLOW_REMOTE) { $env:KAEL_GATEWAY_ALLOW_REMOTE } elseif ($env:JEV_GATEWAY_ALLOW_REMOTE) { $env:JEV_GATEWAY_ALLOW_REMOTE } else { '0' }
$token = if (-not [string]::IsNullOrWhiteSpace($env:KAEL_GATEWAY_TOKEN)) { $env:KAEL_GATEWAY_TOKEN.Trim() } elseif (-not [string]::IsNullOrWhiteSpace($env:JEV_GATEWAY_TOKEN)) { $env:JEV_GATEWAY_TOKEN.Trim() } else { '' }
$tokenFile = Join-Path $state 'gateway.token'

function Test-LoopbackAddr {
    param([string]$Target)
    $lower = $Target.ToLowerInvariant()
    if ($lower -eq 'localhost' -or $lower.StartsWith('localhost:') -or $lower -eq '[::1]' -or $lower.StartsWith('[::1]:')) {
        return $true
    }
    $hostPart = $lower.Split(':')[0]
    $ip = $null
    if ([System.Net.IPAddress]::TryParse($hostPart, [ref]$ip)) {
        return [System.Net.IPAddress]::IsLoopback($ip)
    }
    return $false
}

function Ensure-GatewayToken {
    if ($script:token) { return }
    if ((-not (Test-LoopbackAddr $addr)) -or ($allowRemote -eq '1')) {
        if (Test-Path $tokenFile) {
            $rawToken = Get-Content -Raw -Path $tokenFile
            if (-not [string]::IsNullOrWhiteSpace($rawToken)) {
                $script:token = $rawToken.Trim()
                return
            }
        }
        $bytes = New-Object byte[] 32
        [System.Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($bytes)
        $script:token = ($bytes | ForEach-Object { $_.ToString('x2') }) -join ''
        $tmpToken = "$tokenFile.tmp.$PID"
        Set-Content -Path $tmpToken -Value $script:token -Encoding Ascii -NoNewline
        Move-Item -Force -Path $tmpToken -Destination $tokenFile
    }
}

function Set-GatewayTokenHeader {
    param([string]$Value)
    if (-not $Value) { return }
    $kept = @()
    if ($env:ANTHROPIC_CUSTOM_HEADERS) {
        foreach ($line in ($env:ANTHROPIC_CUSTOM_HEADERS -split "`r?`n")) {
            if (-not $line) { continue }
            if ($line.ToLowerInvariant().StartsWith('x-kael-gateway-token:')) { continue }
            $kept += $line
        }
    }
    $kept += "X-Kael-Gateway-Token: $Value"
    $env:ANTHROPIC_CUSTOM_HEADERS = $kept -join "`n"
}

function Test-GatewayUp {
    try {
        Invoke-WebRequest -Uri "http://$addr/healthz" -UseBasicParsing -TimeoutSec 1 | Out-Null
        return $true
    } catch {
        return $false
    }
}

if (-not (Test-GatewayUp)) {
    Ensure-GatewayToken
    $env:KAEL_GATEWAY_ADDR = $addr
    $env:JEV_GATEWAY_ADDR = $addr
    $env:KAEL_GATEWAY_ALLOW_REMOTE = $allowRemote
    $env:JEV_GATEWAY_ALLOW_REMOTE = $allowRemote
    if ($token) {
        $env:KAEL_GATEWAY_TOKEN = $token
        $env:JEV_GATEWAY_TOKEN = $token
    }
    Start-Process -FilePath $gatewayPath -WindowStyle Hidden `
        -RedirectStandardOutput (Join-Path $state 'gateway.out') `
        -RedirectStandardError (Join-Path $state 'gateway.err')
    for ($i = 0; $i -lt 30; $i++) {
        if (Test-GatewayUp) { break }
        Start-Sleep -Milliseconds 100
    }
    if (-not (Test-GatewayUp)) {
        [Console]::Error.WriteLine("kael-claude: kael-gateway didn't start; see $state\gateway.out and gateway.err")
        exit 1
    }
} elseif ((-not $token) -and ((-not (Test-LoopbackAddr $addr)) -or ($allowRemote -eq '1')) -and (Test-Path $tokenFile) -and ((Get-Item $tokenFile).Length -gt 0)) {
    $rawToken = Get-Content -Raw -Path $tokenFile
    if ($null -ne $rawToken) { $token = $rawToken.Trim() }
}

if ($token) {
    $env:KAEL_GATEWAY_TOKEN = $token
    $env:JEV_GATEWAY_TOKEN = $token
    Set-GatewayTokenHeader $token
}

$env:ANTHROPIC_BASE_URL = "http://$addr"
$env:CLAUDE_CODE_GATEWAY_HINT_HEADERS = '1'
# The folder, in hex, for the gateway alone, as scripts/kael-claude explains.
$env:KAEL_FOLDER = -join ([System.Text.Encoding]::UTF8.GetBytes($PWD.ProviderPath) | ForEach-Object { $_.ToString('x2') })
$otherHeaders = @("$env:ANTHROPIC_CUSTOM_HEADERS" -split "`n" | Where-Object { $_ -and $_ -notlike 'x-kael-folder:*' })
$env:ANTHROPIC_CUSTOM_HEADERS = ($otherHeaders + "x-kael-folder: $env:KAEL_FOLDER") -join "`n"
$env:ANTHROPIC_CUSTOM_MODEL_OPTION = 'kael[1m]'
$env:ANTHROPIC_CUSTOM_MODEL_OPTION_NAME = 'Kael'
$env:ANTHROPIC_CUSTOM_MODEL_OPTION_DESCRIPTION = 'Routes each turn: Sonnet, or Opus for hard and security work'

# Claude Code doesn't recognize the name `kael`: this row makes it treat Kael as Opus 5.6 (medium
# effort, 128K output), as scripts/kael-claude explains. A file, because Windows PowerShell drops
# the quotes of JSON passed as an argument.
$settings = @()
$claudeDir = if ($env:CLAUDE_CONFIG_DIR) { $env:CLAUDE_CONFIG_DIR } else { Join-Path $home_dir '.claude' }
$userSettings = Join-Path $claudeDir 'settings.json'
if (-not ((Test-Path $userSettings) -and (Select-String -Path $userSettings -Pattern '"modelPicker"' -SimpleMatch -Quiet))) {
    $settingsFile = Join-Path $state 'claude-settings.json'
    $row = @{ model = 'kael[1m]'; label = 'Kael'; description = 'Routes each turn: Sonnet, or Opus for hard and security work'; behavesAs = 'claude-opus-5-6' }
    @{ modelPicker = @{ options = @($row) } } | ConvertTo-Json -Depth 5 | Set-Content -Path $settingsFile -Encoding Ascii
    $settings = @("--settings=$settingsFile")
}

# The delegate tool (MCP server `kael`), per project folder; KAEL_DELEGATE=off (or JEV_DELEGATE=off) skips it. Written with
# `=` so a prompt typed after `--mcp-config <file>` is not read as another config file.
$mcp = @()
$delegate = Get-Command kael-delegate-mcp -ErrorAction SilentlyContinue
if (-not $delegate) { $delegate = Get-Command jev-delegate-mcp -ErrorAction SilentlyContinue }
$delegateSetting = if ($env:KAEL_DELEGATE) { $env:KAEL_DELEGATE } else { $env:JEV_DELEGATE }
if (($delegateSetting -ne 'off') -and $delegate) {
    $sha = [System.Security.Cryptography.SHA1]::Create()
    $bytes = $sha.ComputeHash([System.Text.Encoding]::UTF8.GetBytes($PWD.Path))
    $key = (($bytes | ForEach-Object { $_.ToString('x2') }) -join '').Substring(0, 12)
    $cfg = Join-Path $state "mcp-delegate-claude-$key.json"
    $config = @{ mcpServers = @{ kael = @{ command = $delegate.Source; args = @('--dir', $PWD.Path) } } }
    $config | ConvertTo-Json -Depth 5 | Set-Content -Path $cfg -Encoding UTF8
    $mcp = @("--mcp-config=$cfg")
}

foreach ($a in $args) {
    if ($a -eq '--model' -or $a -like '--model=*') {
        & claude @mcp @args
        exit $LASTEXITCODE
    }
}

# Orchestrate mode (off by default; /orchestrate on turns it on for a session).
$dataRoot = if ($env:XDG_DATA_HOME) { $env:XDG_DATA_HOME } else { Join-Path $home_dir '.local\share' }
# The MSI installs the mod beside the programs; the jev-orchestrate ones are from before the rename.
$candidates = @(
    (Join-Path $dataRoot 'kael\mods\kael-orchestrate'),
    (Join-Path $PSScriptRoot 'mods\kael-orchestrate'),
    (Join-Path $dataRoot 'jev-router\mods\jev-orchestrate'),
    (Join-Path $PSScriptRoot 'mods\jev-orchestrate')
)
$mod = $candidates | Where-Object { Test-Path $_ -PathType Container } | Select-Object -First 1
$plugin = @()
if ($mod) { $plugin = @('--plugin-dir', $mod) }
& claude @mcp --model 'kael[1m]' @settings @plugin @args
exit $LASTEXITCODE
