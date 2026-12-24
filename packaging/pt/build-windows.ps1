# Fetch the Windows lyrebird pluggable-transport client for the portable ZIP.
#
# Same provenance model as Linux (packaging/pt/README.md) and Android
# (packaging/android/pt-provenance.md): lyrebird ships unmodified from the
# official Tor Browser release, here the Windows expert bundle of the same
# 16.0.4 release the other platforms use. Building lyrebird from source was
# rejected: upstream publishes no standalone Windows release asset, and a
# source build would diverge from the Tor Browser build the Linux and
# Android packages already ship.
#
# The bundle is verified against Tor's own sha256sums-signed-build.txt from
# the same release directory (fetched over HTTPS from dist.torproject.org).
# The verified bundle hash is printed so it can be pinned below after the
# first CI run; set $pinnedSha256 to enforce it on every later build.
#
# Output: target/pt/lyrebird.exe and target/pt/LICENSE.lyrebird
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$cache = Join-Path $root 'target\pt'
New-Item -ItemType Directory -Force $cache | Out-Null

$version = '16.0.4'
$bundleName = "tor-expert-bundle-windows-x86_64-$version.tar.gz"
$baseUrl = "https://dist.torproject.org/torbrowser/$version"
$pinnedSha256 = ''

$bundle = Join-Path $cache $bundleName
if (-not (Test-Path $bundle)) {
    Invoke-WebRequest "$baseUrl/$bundleName" -OutFile "$bundle.part"
    Move-Item "$bundle.part" $bundle
}
$sumsFile = Join-Path $cache 'sha256sums-signed-build.txt'
Invoke-WebRequest "$baseUrl/sha256sums-signed-build.txt" -OutFile $sumsFile
$expected = $null
foreach ($line in Get-Content $sumsFile) {
    if ($line -match '^([0-9a-fA-F]{64})\s+\*?(.+)$' -and $Matches[2].Trim() -eq $bundleName) {
        $expected = $Matches[1].ToLower()
    }
}
if (-not $expected) { throw "$bundleName not listed in sha256sums-signed-build.txt" }
$actual = (Get-FileHash $bundle -Algorithm SHA256).Hash.ToLower()
if ($actual -ne $expected) { throw "Invalid lyrebird bundle: $actual != $expected" }
if ($pinnedSha256 -and $actual -ne $pinnedSha256) { throw "Lyrebird bundle hash changed: $actual" }
Write-Output "lyrebird bundle $bundleName sha256 $actual (verified against Tor sha256sums-signed-build.txt)"

$src = Join-Path $cache "expert-bundle-$([guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory $src | Out-Null
try {
    tar -xzf $bundle -C $src
    if ($LASTEXITCODE) { throw 'Could not extract Tor expert bundle' }
    $binary = Get-ChildItem $src -Recurse -Filter 'lyrebird.exe' | Select-Object -First 1
    if (-not $binary) { throw 'lyrebird.exe not found in Tor expert bundle' }
    Copy-Item $binary.FullName (Join-Path $cache 'lyrebird.exe')
    # The expert bundle may not carry a standalone license file; fall back to
    # the provenance README so the ZIP always ships attribution for lyrebird.
    $license = Get-ChildItem $src -Recurse -File |
        Where-Object { $_.Name -match '^(LICENSE|LICENCE|COPYING)' } |
        Select-Object -First 1
    if ($license) {
        Copy-Item $license.FullName (Join-Path $cache 'LICENSE.lyrebird')
    } else {
        Copy-Item (Join-Path $PSScriptRoot 'README.md') (Join-Path $cache 'LICENSE.lyrebird')
    }
} finally {
    Remove-Item -Recurse -Force $src -ErrorAction SilentlyContinue
}
Write-Output "Built $(Join-Path $cache 'lyrebird.exe')"
