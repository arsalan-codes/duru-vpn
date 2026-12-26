# Build lantern.exe from the pinned Radiance revision for the Windows
# portable package. Mirrors packaging/lantern/build.sh (host/android).
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$cache = Join-Path $root 'target\proxies'
New-Item -ItemType Directory -Force $cache | Out-Null
$rev = 'ea33a3b5de1f'
$archive = Join-Path $cache "radiance-$rev.tar.gz"
if (-not (Test-Path $archive)) {
    Invoke-WebRequest "https://codeload.github.com/getlantern/radiance/tar.gz/$rev" -OutFile "$archive.part"
    Move-Item "$archive.part" $archive
}
$digest = 'b7dc6e2c91bb21965d062df43b5a11260daa7f588dcbfdee5264597a1eee24c3'
if ((Get-FileHash $archive -Algorithm SHA256).Hash.ToLower() -ne $digest) {
    throw 'Invalid Radiance archive'
}
$src = Join-Path $cache "radiance-build-$([guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory $src | Out-Null
try {
    tar -xzf $archive -C $src --strip-components=1
    if ($LASTEXITCODE) { throw 'Could not extract Radiance archive' }
    Copy-Item (Join-Path $src 'LICENSE') (Join-Path $cache 'LICENSE.lantern')
    # Same novpn Android interface-monitor patch as build.sh; it is a no-op
    # for the Windows build but keeps both builds on identical Radiance source.
    # Idempotent and CRLF-proof: skip when already applied, tolerate CRLF
    # from a Windows checkout (the original failure: the patch was checked
    # out CRLF while the Radiance tarball is LF, so git apply rejected it).
    # Second patch mirrors build.sh: RADIANCE_OUTBOUND_SOCKS_ADDRESS lets
    # Lantern sit behind another engine in a Duru chain.
    foreach ($patchName in 'radiance-novpn-android.patch', 'radiance-outbound-socks.patch') {
        $patchFile = Join-Path $PSScriptRoot $patchName
        git -C $src apply --reverse --check --ignore-whitespace $patchFile 2>$null
        if ($LASTEXITCODE -ne 0) {
            git -C $src apply --ignore-whitespace $patchFile
            if ($LASTEXITCODE) { throw "Could not apply Radiance patch $patchName" }
        }
    }
    $global:LASTEXITCODE = 0
    $cmdDir = Join-Path $src 'cmd\duru'
    New-Item -ItemType Directory $cmdDir | Out-Null
    Copy-Item (Join-Path $PSScriptRoot 'main.go'), (Join-Path $PSScriptRoot 'location.go'), (Join-Path $PSScriptRoot 'umask_unix.go'), (Join-Path $PSScriptRoot 'umask_windows.go') $cmdDir
    # Report the real app version to Lantern instead of upstream's "dev".
    $version = (Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version = "([^"]+)"' |
        Select-Object -First 1).Matches[0].Groups[1].Value
    if (-not $version) { throw 'Could not read version from Cargo.toml' }
    $env:GOTOOLCHAIN = 'go1.26.12'
    $env:CGO_ENABLED = '0'
    Push-Location $src
    try {
        go build -mod=readonly -trimpath `
            -tags 'novpn,with_gvisor,with_quic,with_dhcp,with_wireguard,with_utls,with_acme' `
            -ldflags "-s -w -checklinkname=0 -X github.com/getlantern/radiance/common.Version=$version" `
            -o (Join-Path $cache 'lantern.exe') ./cmd/duru
        if ($LASTEXITCODE) { throw 'Lantern build failed' }
    } finally { Pop-Location }
} finally {
    Remove-Item -Recurse -Force $src -ErrorAction SilentlyContinue
}
