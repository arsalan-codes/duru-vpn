# Build DuruVPN-<version>-Setup.exe with Inno Setup from the staged
# DuruVPN folder that package.ps1 assembled (same payload as the ZIP).
#
# The windows-2025 GitHub runner image ships neither Inno Setup nor NSIS,
# so the compiler is fetched here: a pinned official release, verified by
# SHA-256 before it runs, installed silently for the current user into a
# cache folder that later runs reuse. A preinstalled ISCC.exe is used
# as-is when one is already on PATH or in the standard locations.
$ErrorActionPreference = 'Stop'

$innoVersion = '6.7.3'
$innoUrl = "https://github.com/jrsoftware/issrc/releases/download/is-6_7_3/innosetup-$innoVersion.exe"
$innoSha256 = '9c73c3bae7ed48d44112a0f48e66742c00090bdb5bef71d9d3c056c66e97b732'

if (-not (Test-Path 'DuruVPN/duru-vpn-ui.exe')) {
    throw 'Staged DuruVPN folder not found; run packaging/windows/package.ps1 first'
}
$cargo = Get-Content 'Cargo.toml' -Raw
if ($cargo -notmatch '(?m)^version = "([0-9]+\.[0-9]+\.[0-9]+)"') {
    throw 'Could not read the version from Cargo.toml'
}
$version = $Matches[1]

function Find-Iscc {
    $onPath = Get-Command 'ISCC.exe' -ErrorAction SilentlyContinue
    if ($onPath) { return $onPath.Source }
    foreach ($candidate in @(
        (Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe"),
        (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'),
        (Join-Path $env:ProgramFiles 'Inno Setup 6\ISCC.exe'),
        (Join-Path $env:LOCALAPPDATA "duru-vpn-ci\innosetup-$innoVersion\ISCC.exe")
    )) {
        if (Test-Path $candidate) { return $candidate }
    }
    return $null
}

$iscc = Find-Iscc
if (-not $iscc) {
    $setup = "innosetup-$innoVersion.exe"
    if (-not (Test-Path $setup) -or
        (Get-FileHash $setup).Hash.ToLower() -ne $innoSha256) {
        Invoke-WebRequest $innoUrl -OutFile $setup
    }
    if ((Get-FileHash $setup).Hash.ToLower() -ne $innoSha256) {
        throw "Inno Setup $innoVersion download failed SHA-256 verification"
    }
    $installDir = Join-Path $env:LOCALAPPDATA "duru-vpn-ci\innosetup-$innoVersion"
    $process = Start-Process (Resolve-Path $setup).Path -Wait -PassThru -ArgumentList @(
        '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/CURRENTUSER',
        "/DIR=$installDir"
    )
    if ($process.ExitCode -ne 0) {
        throw "Inno Setup $innoVersion install failed: exit $($process.ExitCode)"
    }
    $iscc = Find-Iscc
    if (-not $iscc) { throw 'ISCC.exe not found after installing Inno Setup' }
}

$stage = (Resolve-Path 'DuruVPN').Path
$output = (Resolve-Path '.').Path
& $iscc "/DMyAppVersion=$version" "/DStageDir=$stage" "/DOutputDir=$output" `
    'packaging/windows/installer.iss'
if ($LASTEXITCODE) { throw "Inno Setup compile failed: exit $LASTEXITCODE" }

$installer = "DuruVPN-$version-Setup.exe"
if (-not (Test-Path $installer)) { throw "$installer was not produced" }
$item = Get-Item $installer
if ($item.Length -lt 1MB) { throw "$installer is suspiciously small: $($item.Length) bytes" }
Write-Output "Built $installer ($([math]::Round($item.Length / 1MB, 1)) MB) with Inno Setup $innoVersion"
