$ErrorActionPreference = 'Stop'
$stage = New-Item -ItemType Directory -Path 'DuruVPN'
Copy-Item target/release/duru-vpn.exe,target/release/duru-vpn-ui.exe,LICENSE,packaging/windows/README.txt $stage
function Install-ProxyCore($name, $url, $digest) {
    Invoke-WebRequest $url -OutFile "$name.zip"
    if ((Get-FileHash "$name.zip").Hash -ne $digest) { throw "Invalid $name archive" }
    Expand-Archive "$name.zip" -DestinationPath $name
    $binary = Get-ChildItem $name -Recurse -Filter "$name.exe" | Select-Object -First 1
    Copy-Item $binary.FullName $stage
    if ($name -eq "sing-box") { Copy-Item (Join-Path $binary.DirectoryName libcronet.dll) $stage }
    Copy-Item (Join-Path $binary.DirectoryName LICENSE) "$stage/LICENSE.$name"
    & "$stage/$name.exe" version
    if ($LASTEXITCODE) { throw "$name failed to launch" }
}
Install-ProxyCore xray https://github.com/XTLS/Xray-core/releases/download/v26.11.9/Xray-windows-64.zip 1262522266337b824f07beb8e1375786b437683b3890105469088f8e17e0a69d
Install-ProxyCore sing-box https://github.com/SagerNet/sing-box/releases/download/v1.14.10/sing-box-1.14.10-windows-amd64.zip d7511909646e200c4e37ca518755d9c111d890eb41db7314e88c92c5f8005a77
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
& "$stage/duru-vpn.exe" check --config examples/duru-vpn.toml
if ($LASTEXITCODE) { throw 'Configuration smoke test failed' }
$gui = Start-Process "$stage/duru-vpn-ui.exe" -PassThru
try {
    if ($gui.WaitForExit(8000)) { throw "GUI exited early: $($gui.ExitCode)" }
} finally {
    if (!$gui.HasExited) { $gui.Kill($true) }
}
Compress-Archive -Path $stage.FullName -DestinationPath duru-vpn-0.9.6-1-windows-x64.zip
