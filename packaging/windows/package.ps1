# Assemble the portable Windows ZIP (and the staged payload the Inno
# Setup installer is built from) with full desktop parity: every engine
# (Tor/Arti in-process, Aether, Psiphon, Lantern, Xray, sing-box), the
# lyrebird pluggable-transport client for bridges, and wintun.dll for the
# sing-box System Tunnel. Everything sits next to duru-vpn.exe, where the
# engine looks for its sidecars.
#
# Prerequisites (the windows.yml workflow builds these first):
#   cargo build --release --bin duru-vpn
#   cargo build --release --manifest-path ui/src-tauri/Cargo.toml --features custom-protocol
#   bash packaging/aether/build-engine.sh windows   -> target/aether-windows/aether.exe
#   bash packaging/psiphon/build-engine.sh windows  -> target/psiphon/duru-vpn-psiphon.exe
# Lantern, lyrebird, Xray, sing-box and Wintun are fetched/built here.
$ErrorActionPreference = 'Stop'
if (Test-Path 'DuruVPN') { Remove-Item 'DuruVPN' -Recurse -Force }
$stage = New-Item -ItemType Directory -Path 'DuruVPN'
Copy-Item target/release/duru-vpn.exe,target/release/duru-vpn-ui.exe,LICENSE,packaging/windows/README.txt $stage

# Launch a bundled binary and require that it starts: exiting with 0/1/2 on
# a help/version probe is fine, and so is still running after the timeout
# (a PT client waiting for its environment). A crash exit code is not.
function Invoke-SmokeTest($name, $path, $arguments) {
    $process = Start-Process $path -ArgumentList $arguments -PassThru -NoNewWindow
    if ($process.WaitForExit(10000)) {
        if ($process.ExitCode -notin 0, 1, 2) {
            throw "$name smoke test failed: exit $($process.ExitCode)"
        }
    } else {
        $process.Kill($true)
        Write-Output "$name still running after 10s; launched OK, killed"
    }
    $global:LASTEXITCODE = 0
}

function Install-ProxyCore($name, $url, $digest) {
    # Reuse a cached archive only when it still matches the pinned hash;
    # anything else is downloaded fresh and verified the same way.
    if (-not (Test-Path "$name.zip") -or (Get-FileHash "$name.zip").Hash -ne $digest) {
        Invoke-WebRequest $url -OutFile "$name.zip"
    }
    if ((Get-FileHash "$name.zip").Hash -ne $digest) { throw "Invalid $name archive" }
    Expand-Archive "$name.zip" -DestinationPath $name -Force
    $binary = Get-ChildItem $name -Recurse -Filter "$name.exe" | Select-Object -First 1
    Copy-Item $binary.FullName $stage
    if ($name -eq "sing-box") { Copy-Item (Join-Path $binary.DirectoryName libcronet.dll) $stage }
    Copy-Item (Join-Path $binary.DirectoryName LICENSE) "$stage/LICENSE.$name"
    & "$stage/$name.exe" version
    if ($LASTEXITCODE) { throw "$name failed to launch" }
}
Install-ProxyCore xray https://github.com/XTLS/Xray-core/releases/download/v26.11.9/Xray-windows-64.zip 1262522266337b824f07beb8e1375786b437683b3890105469088f8e17e0a69d
Install-ProxyCore sing-box https://github.com/SagerNet/sing-box/releases/download/v1.14.10/sing-box-1.14.10-windows-amd64.zip d7511909646e200c4e37ca518755d9c111d890eb41db7314e88c92c5f8005a77

# DNS tunnel clients (last-resort networks where only DNS still works).
$dnsDir = Join-Path $PWD 'target/dns-tunnels'
New-Item -ItemType Directory -Force $dnsDir | Out-Null
function Get-PinnedDnsFile($name, $url, $digest) {
    $path = Join-Path $dnsDir $name
    if (-not (Test-Path $path) -or (Get-FileHash $path -Algorithm SHA256).Hash.ToLower() -ne $digest) {
        Invoke-WebRequest $url -OutFile $path
    }
    if ((Get-FileHash $path -Algorithm SHA256).Hash.ToLower() -ne $digest) {
        throw "Invalid $name archive"
    }
    return $path
}
function Expand-DnsBinary($archive, $pattern, $targetName) {
    $dir = Join-Path $dnsDir ("unpack-" + [IO.Path]::GetFileNameWithoutExtension($archive))
    if (Test-Path $dir) { Remove-Item $dir -Recurse -Force }
    Expand-Archive $archive -DestinationPath $dir -Force
    $binary = Get-ChildItem $dir -Recurse -File | Where-Object { $_.Name -like $pattern } | Select-Object -First 1
    if (-not $binary) { throw "$pattern not found in $archive" }
    Copy-Item $binary.FullName (Join-Path $stage $targetName)
}
$masterZip = Get-PinnedDnsFile 'MasterDnsVPN_Client_Windows_AMD64.zip' 'https://github.com/masterking32/MasterDnsVPN/releases/download/v2026.11.18.210322-7198b45/MasterDnsVPN_Client_Windows_AMD64.zip' '168b6a3f88d49b7bb4856069c95cf2c487637e4123526a616f28e7958ea315ad'
Expand-DnsBinary $masterZip 'MasterDnsVPN_Client_Windows_AMD64_*.exe' 'masterdns-client.exe'
$stormZip = Get-PinnedDnsFile 'StormDNS_Client_Windows_AMD64.zip' 'https://github.com/nullroute1970/StormDNS/releases/download/v2026.05.13.223445-87348df/StormDNS_Client_Windows_AMD64.zip' '090049525fe044d2ebdf0bc620f5f0e85efa26c562bcf61654bdf486d3293a48'
Expand-DnsBinary $stormZip 'StormDNS_Client_Windows_AMD64_*.exe' 'stormdns-client.exe'
$dnsttExe = Get-PinnedDnsFile 'dnstt-client-windows-amd64.exe' 'https://github.com/net2share/dnstt/releases/download/v1.20260501.0/dnstt-client-windows-amd64.exe' '7ab2852e30edd1af547d8b8af14ef65863ad677255fc1cc54351b7e25881c4d6'
Copy-Item $dnsttExe (Join-Path $stage 'dnstt-client.exe')
$vaydnsExe = Get-PinnedDnsFile 'vaydns-client-windows-amd64.exe' 'https://github.com/net2share/vaydns/releases/download/v0.4.1/vaydns-client-windows-amd64.exe' '5289e188a395e2c9bd62eb9687776382a2adf2d42a8e09f6c9cf071e14711993'
Copy-Item $vaydnsExe (Join-Path $stage 'vaydns-client.exe')
$soarOut = Join-Path $dnsDir 'soar-client.exe'
Push-Location 'packaging/dns/soar'
try {
    $env:GOTOOLCHAIN = 'auto'
    & go build -trimpath -ldflags '-s -w' -o $soarOut .
    if ($LASTEXITCODE) { throw "soar-client build failed: $LASTEXITCODE" }
} finally {
    Pop-Location
}
Copy-Item $soarOut (Join-Path $stage 'soar-client.exe')
foreach ($entry in @(
    @{ Name = 'masterdns'; Url = 'https://raw.githubusercontent.com/masterking32/MasterDnsVPN/v2026.11.18.210322-7198b45/LICENSE' },
    @{ Name = 'stormdns'; Url = 'https://raw.githubusercontent.com/nullroute1970/StormDNS/v2026.05.13.223445-87348df/LICENSE' },
    @{ Name = 'dnstt'; Url = 'https://raw.githubusercontent.com/net2share/dnstt/v1.20260501.0/COPYING' },
    @{ Name = 'vaydns'; Url = 'https://raw.githubusercontent.com/net2share/vaydns/v0.4.1/COPYING' },
    @{ Name = 'soar'; Url = 'https://raw.githubusercontent.com/getlantern/soar/v0.2.6/LICENSE' }
)) {
    $license = Join-Path $dnsDir ("LICENSE." + $entry.Name)
    Invoke-WebRequest $entry.Url -OutFile $license
    Copy-Item $license (Join-Path $stage ("LICENSE.dns-" + $entry.Name))
}
Invoke-SmokeTest 'masterdns-client.exe' "$stage/masterdns-client.exe" '-version'
Invoke-SmokeTest 'stormdns-client.exe' "$stage/stormdns-client.exe" '-version'
Invoke-SmokeTest 'dnstt-client.exe' "$stage/dnstt-client.exe" '-h'
Invoke-SmokeTest 'vaydns-client.exe' "$stage/vaydns-client.exe" '-h'
Invoke-SmokeTest 'soar-client.exe' "$stage/soar-client.exe" '-h'

# sing-box must accept a System Tunnel (TUN inbound) configuration; this is
# the shape the engine generates on Windows. `check` only validates, it does
# not create the adapter, so no administrator rights are needed here.
$tunConfig = Join-Path $env:TEMP 'duru-vpn-sing-box-tun-check.json'
@'
{
  "log": {
    "level": "warn"
  },
  "dns": {
    "servers": [
      {
        "type": "fakeip",
        "tag": "fakeip",
        "inet4_range": "198.18.0.0/15",
        "inet6_range": "fc00::/18"
      },
      {
        "type": "local",
        "tag": "local"
      }
    ],
    "rules": [
      {
        "query_type": [
          "A",
          "AAAA"
        ],
        "server": "fakeip"
      }
    ],
    "final": "local"
  },
  "inbounds": [
    {
      "type": "tun",
      "tag": "tun-in",
      "interface_name": "duru0",
      "address": [
        "172.19.0.1/30",
        "fdfe:dcba:9876::1/126"
      ],
      "mtu": 1500,
      "auto_route": true,
      "strict_route": true,
      "stack": "system",
      "route_exclude_address": [
        "10.0.0.0/8",
        "172.16.0.0/12",
        "192.168.0.0/16",
        "169.254.0.0/16",
        "224.0.0.0/4",
        "255.255.255.255/32",
        "203.0.113.7/32",
        "2001:db8::1/128"
      ]
    }
  ],
  "outbounds": [
    {
      "type": "socks",
      "tag": "proxy",
      "server": "127.0.0.1",
      "server_port": 19050,
      "version": "5"
    },
    {
      "type": "direct",
      "tag": "direct"
    }
  ],
  "route": {
    "rules": [
      {
        "action": "sniff"
      },
      {
        "process_name": [
          "duru-vpn.exe",
          "sing-box.exe",
          "firefox.exe"
        ],
        "outbound": "direct"
      },
      {
        "protocol": "dns",
        "action": "hijack-dns"
      },
      {
        "ip_cidr": [
          "198.18.0.0/15",
          "fc00::/18"
        ],
        "outbound": "proxy"
      },
      {
        "ip_is_private": true,
        "outbound": "direct"
      }
    ],
    "final": "proxy",
    "auto_detect_interface": true,
    "default_domain_resolver": "local"
  }
}
'@ | Set-Content $tunConfig -Encoding ascii
& "$stage/sing-box.exe" check -c $tunConfig
if ($LASTEXITCODE) { throw 'sing-box TUN configuration check failed' }

# Wintun driver DLL for the sing-box System Tunnel. sing-box loads
# wintun.dll from next to its own executable; the adapter itself is created
# at connect time and needs administrator rights (see README.txt).
$wintunUrl = 'https://www.wintun.net/builds/wintun-0.14.1.zip'
$wintunDigest = '07c256185d6ee3652e09fa55c0b673e2624b565e02c4b9091c79ca7d2f24ef51'
if (-not (Test-Path 'wintun.zip') -or (Get-FileHash 'wintun.zip').Hash.ToLower() -ne $wintunDigest) {
    Invoke-WebRequest $wintunUrl -OutFile 'wintun.zip'
}
if ((Get-FileHash 'wintun.zip').Hash.ToLower() -ne $wintunDigest) { throw 'Invalid wintun archive' }
Expand-Archive 'wintun.zip' -DestinationPath 'wintun' -Force
$wintunDll = Get-ChildItem 'wintun' -Recurse -Filter 'wintun.dll' |
    Where-Object { $_.FullName -match 'bin[\\/]amd64[\\/]wintun\.dll$' } |
    Select-Object -First 1
if (-not $wintunDll) { throw 'bin/amd64/wintun.dll not found in wintun archive' }
Copy-Item $wintunDll.FullName $stage
$wintunLicense = Get-ChildItem 'wintun' -Recurse -File |
    Where-Object { $_.Name -match '^(LICENSE|LICENCE|COPYING)' } |
    Select-Object -First 1
if (-not $wintunLicense) { throw 'Wintun license not found in wintun archive' }
Copy-Item $wintunLicense.FullName "$stage/LICENSE.wintun"

# Lantern (Radiance) is built from the pinned upstream revision and must
# sit next to duru-vpn.exe, where binary() looks for lantern.exe. Without
# it the Lantern mode always failed with "Radiance is missing".
& ./packaging/lantern/build.ps1
Copy-Item target/proxies/lantern.exe $stage
Copy-Item target/proxies/LICENSE.lantern "$stage/LICENSE.lantern"
# Smoke test: invalid arguments must exit 2 with a message, not crash.
$env:RADIANCE_SOCKS_ADDRESS = ''
& "$stage/lantern.exe" 2>$null
if ($LASTEXITCODE -ne 2) { throw "lantern.exe smoke test failed: $LASTEXITCODE" }
$global:LASTEXITCODE = 0

# Aether and Psiphon sidecars, built by the workflow before packaging.
foreach ($sidecar in @(
    @{ Source = 'target/aether-windows/aether.exe'; Name = 'aether.exe';
       Build = 'bash packaging/aether/build-engine.sh windows' },
    @{ Source = 'target/psiphon/duru-vpn-psiphon.exe'; Name = 'duru-vpn-psiphon.exe';
       Build = 'bash packaging/psiphon/build-engine.sh windows' }
)) {
    if (-not (Test-Path $sidecar.Source)) {
        throw "$($sidecar.Name) missing at $($sidecar.Source); build it first: $($sidecar.Build)"
    }
    Copy-Item $sidecar.Source $stage
}
Copy-Item third_party/aether/LICENSE "$stage/LICENSE.aether"
Copy-Item third_party/aether/license-texts "$stage/aether-license-texts" -Recurse
if (-not (Test-Path 'target/psiphon/LICENSE')) { throw 'Psiphon license missing; rebuild the Psiphon sidecar' }
Copy-Item target/psiphon/LICENSE "$stage/LICENSE.psiphon"
Invoke-SmokeTest 'aether.exe' "$stage/aether.exe" '--help'
Invoke-SmokeTest 'duru-vpn-psiphon.exe' "$stage/duru-vpn-psiphon.exe" '-h'

# Lyrebird pluggable-transport client (obfs4/WebTunnel/Snowflake/meek_lite)
# for Tor bridges, fetched unmodified from the Tor Browser expert bundle.
& ./packaging/pt/build-windows.ps1
Copy-Item target/pt/lyrebird.exe $stage
Copy-Item target/pt/LICENSE.lyrebird "$stage/LICENSE.lyrebird"
Invoke-SmokeTest 'lyrebird.exe' "$stage/lyrebird.exe" '--help'

# Managed transports must work through the engine's hidden pt-launch (the
# path Arti and Aether actually use on Windows) with redirected pipes and
# no console: the PT protocol greeting has to come back untouched.
$ptInfo = New-Object System.Diagnostics.ProcessStartInfo
$ptInfo.FileName = (Resolve-Path "$stage/duru-vpn.exe").Path
$ptInfo.Arguments = 'pt-launch -- "' + (Resolve-Path "$stage/lyrebird.exe").Path + '"'
$ptInfo.UseShellExecute = $false
$ptInfo.CreateNoWindow = $true
$ptInfo.RedirectStandardInput = $true
$ptInfo.RedirectStandardOutput = $true
$ptInfo.RedirectStandardError = $true
$ptInfo.EnvironmentVariables['TOR_PT_MANAGED_TRANSPORT_VER'] = '1'
$ptInfo.EnvironmentVariables['TOR_PT_STATE_LOCATION'] = Join-Path $env:TEMP 'duru-vpn-pt-smoke'
$ptInfo.EnvironmentVariables['TOR_PT_EXIT_ON_STDIN_CLOSE'] = '1'
$ptInfo.EnvironmentVariables['TOR_PT_CLIENT_TRANSPORTS'] = 'obfs4,webtunnel,snowflake,meek_lite'
$pt = [System.Diagnostics.Process]::Start($ptInfo)
$ptOutput = $pt.StandardOutput.ReadToEndAsync()
$pt.StandardInput.Close()
if (-not $pt.WaitForExit(15000)) { $pt.Kill($true); throw 'pt-launch lyrebird smoke test timed out' }
$greeting = $ptOutput.GetAwaiter().GetResult()
if ($greeting -notmatch 'VERSION 1' -or $greeting -notmatch 'CMETHODS DONE') {
    throw "pt-launch lyrebird greeting missing: $greeting"
}
Write-Output 'pt-launch lyrebird greeting OK (VERSION/CMETHODS DONE, no console)'

python tests/proxy_smoke.py "$stage"
if ($LASTEXITCODE) { throw "Local SOCKS round trip failed" }
& "$stage/duru-vpn.exe" check --config examples/duru-vpn.toml
if ($LASTEXITCODE) { throw 'Configuration smoke test failed' }

# Opening the app must never flash a cmd window: both the UI and the
# engine are GUI-subsystem binaries (PE optional-header subsystem 2).
# The engine re-attaches to a parent terminal for CLI subcommands and
# logs to a file in core mode; sidecar cores are spawned with
# CREATE_NO_WINDOW by the engine, and managed pluggable transports
# (lyrebird/conjure/overrides, including Aether's grandchildren) run
# through `duru-vpn pt-launch`, which starts them with CREATE_NO_WINDOW
# and proxies the PT protocol pipes.
function Get-PeSubsystem($path) {
    $bytes = [System.IO.File]::ReadAllBytes((Resolve-Path $path).Path)
    $peOffset = [System.BitConverter]::ToInt32($bytes, 0x3C)
    # Optional header starts 24 bytes after the PE signature; the
    # subsystem field sits 68 bytes into it for both PE32 and PE32+.
    return [System.BitConverter]::ToUInt16($bytes, $peOffset + 24 + 68)
}
foreach ($guiBinary in 'duru-vpn-ui.exe', 'duru-vpn.exe') {
    $subsystem = Get-PeSubsystem "$stage/$guiBinary"
    if ($subsystem -ne 2) {
        throw "$guiBinary is not a GUI-subsystem binary (subsystem $subsystem); it would open a console window"
    }
}
$gui = Start-Process "$stage/duru-vpn-ui.exe" -PassThru
try {
    if ($gui.WaitForExit(8000)) { throw "GUI exited early: $($gui.ExitCode)" }
} finally {
    if (!$gui.HasExited) { $gui.Kill($true) }
}
$cargoToml = Get-Content 'Cargo.toml' -Raw
if ($cargoToml -notmatch '(?m)^version = "([0-9]+\.[0-9]+\.[0-9]+)"') {
    throw 'Could not read the version from Cargo.toml'
}
Compress-Archive -Path $stage.FullName -DestinationPath "duru-vpn-$($Matches[1])-1-windows-x64.zip" -Force
