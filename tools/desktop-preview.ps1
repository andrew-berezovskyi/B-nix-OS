[CmdletBinding()]
param(
    [ValidateSet('Start', 'Stop', 'Status')]
    [string] $Action = 'Start',
    [ValidateRange(1, 65535)]
    [int] $Port = 47835,
    [ValidateSet('720p', '1080p')]
    [string] $Resolution = '720p',
    [ValidateSet('en', 'uk')]
    [string] $Language = 'en',
    [ValidatePattern('^[A-Za-z0-9 _.-]+$')]
    [string] $Distribution,
    [switch] $NoBrowser
)

$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$wsl = (Get-Command wsl.exe -ErrorAction Stop).Source
$prefix = @()
if ($Distribution) {
    $prefix += @('--distribution', $Distribution)
}
$prefix += @('--cd', $repo, '--exec', 'bash', 'tools/desktop-preview.sh')
$address = "http://127.0.0.1:$Port"
$log = Join-Path $repo "target/bnix/desktop-live/$Port/server.log"

function Test-DesktopPreview {
    try {
        $response = & curl.exe --noproxy '*' --silent --fail --max-time 2 "$address/health"
        return ($LASTEXITCODE -eq 0 -and $response -ceq 'bnix-desktop-live')
    } catch {
        return $false
    }
}

if ($Action -eq 'Stop') {
    & $wsl @prefix stop $Port
    if ($LASTEXITCODE -ne 0) { throw 'WSL could not stop the managed preview.' }
    for ($i = 0; $i -lt 20 -and (Test-DesktopPreview); $i++) { Start-Sleep -Milliseconds 100 }
    if (Test-DesktopPreview) { throw "A preview still responds at $address." }
    return
}

if ($Action -eq 'Status') {
    if (!(Test-DesktopPreview)) { throw "The preview is unavailable at $address. Server log: $log" }
    Write-Output "$address/"
    return
}

if (Test-DesktopPreview) {
    throw "A preview already responds at $address. Use -Action Stop before rebuilding it."
}
& $wsl @prefix prepare $Port $Resolution $Language
if ($LASTEXITCODE -ne 0) { throw 'The locked WSL build failed.' }

# Keep a separate Windows WSL client alive for the lifetime of the server.
$arguments = ($prefix + @('serve', "$Port", $Resolution, $Language) |
    ForEach-Object { if ($_ -match '\s') { '"{0}"' -f $_ } else { $_ } }) -join ' '
$client = Start-Process -FilePath $wsl -ArgumentList $arguments -WindowStyle Hidden -PassThru
for ($i = 0; $i -lt 80; $i++) {
    if (Test-DesktopPreview) {
        Write-Output "$address/"
        if (!$NoBrowser) { Start-Process "$address/" }
        return
    }
    if ($client.HasExited) { break }
    Start-Sleep -Milliseconds 250
}
if (Test-Path -LiteralPath $log) { Get-Content -LiteralPath $log -Tail 10 | Write-Host }
throw "Windows cannot reach $address. Verify the WSL server log and localhost forwarding: $log"
