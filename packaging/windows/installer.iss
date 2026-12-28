; Duru VPN Windows installer (Inno Setup 6).
;
; Built by packaging/windows/build-installer.ps1 from the same staged
; DuruVPN folder that package.ps1 zips for the portable download, so the
; installer and the ZIP always contain identical binaries and sidecars.
;
; The wizard defaults to an all-users install in Program Files (which is
; why Windows asks for administrator approval), but the first page lets
; the user pick a per-user install instead, which needs no administrator
; rights at all. Settings live in the user's profile either way and are
; never touched by install, upgrade or uninstall unless the user
; explicitly answers yes to the uninstall prompt.

#ifndef MyAppVersion
  #define MyAppVersion "0.0.0"
#endif
#ifndef StageDir
  #define StageDir "..\..\DuruVPN"
#endif
#ifndef OutputDir
  #define OutputDir "..\.."
#endif

#define MyAppName "Duru VPN"
#define MyAppPublisher "Duru VPN contributors"
#define MyAppURL "https://github.com/arsalan-codes/duru-vpn"
#define MyAppExeName "duru-vpn-ui.exe"

[Setup]
; A fixed AppId makes upgrades replace the previous version in place and
; keeps a single uninstall entry. Never change it.
AppId={{0CF32AF6-A733-431E-91B3-605D0BEA5D3D}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}/issues
AppUpdatesURL={#MyAppURL}/releases/latest
VersionInfoVersion={#MyAppVersion}.0
VersionInfoDescription={#MyAppName} Setup
DefaultDirName={autopf}\{#MyAppName}
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
; All-users (Program Files) by default; the privileges dialog on the
; first wizard page offers a per-user install with no administrator
; prompt. Administrator rights are only needed for the Program Files
; location itself and, later, for the System Tunnel adapter.
PrivilegesRequired=admin
PrivilegesRequiredOverridesAllowed=dialog commandline
UsePreviousPrivileges=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
OutputDir={#OutputDir}
OutputBaseFilename=DuruVPN-{#MyAppVersion}-Setup
SetupIconFile=..\..\ui\src-tauri\icons\icon.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
UninstallDisplayName={#MyAppName} {#MyAppVersion}
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
; Close a running Duru VPN (tray included) before replacing its files on
; upgrade, and never restart it behind the user's back.
CloseApplications=yes
CloseApplicationsFilter=duru-vpn-ui.exe,duru-vpn.exe,aether.exe,duru-vpn-psiphon.exe,lantern.exe,xray.exe,sing-box.exe,lyrebird.exe,conjure.exe,conjure-client.exe,obfs4proxy.exe,snowflake-client.exe,webtunnel-client.exe,meek-client.exe
RestartApplications=no
; The installer is not code-signed yet, so SmartScreen may warn on first
; run; the welcome text below says so plainly instead of hiding it.

[Messages]
WelcomeLabel2=This will install [name/ver] on your computer.%n%nInstalling for all users puts Duru VPN in Program Files and Windows will ask for administrator approval. Choose "Install for me only" in the install-mode dialog to install without administrator rights.%n%nThis installer is not code-signed yet, so Windows SmartScreen may show a warning the first time you run it. Only continue if you downloaded it from the official Duru VPN GitHub release and its SHA256 matches the published checksum.

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "Shortcuts:"; Flags: checkedonce

[Files]
; The whole staged payload: UI, engine, every sidecar core, wintun.dll,
; licenses and README.txt. Settings are not part of the payload and an
; upgrade therefore keeps them untouched.
Source: "{#StageDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{app}"; IconFilename: "{app}\{#MyAppExeName}"; Comment: "Multi-engine VPN client"
Name: "{group}\Uninstall {#MyAppName}"; Filename: "{uninstallexe}"; Comment: "Remove Duru VPN (your settings are kept unless you choose otherwise)"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{app}"; IconFilename: "{app}\{#MyAppExeName}"; Comment: "Multi-engine VPN client"; Tasks: desktopicon

[Run]
; Launch as the user who started Setup, not as the elevated installer,
; so settings land in the right profile. Connecting with System Tunnel
; on asks for administrator approval (UAC) at connect time.
Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{app}"; Description: "Launch {#MyAppName}"; Flags: nowait postinstall skipifsilent runasoriginaluser
; In-app updates run Setup silently with /RELAUNCH=1: relaunch the new
; build as the original user once the silent upgrade finishes. The
; interactive entry above stays skipifsilent, so this never doubles it
; outside an explicit /RELAUNCH=1 request.
Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{app}"; Flags: nowait runasoriginaluser; Check: ShouldRelaunch

[Code]
function ShouldRelaunch: Boolean;
begin
  Result := ExpandConstant('{param:RELAUNCH|0}') = '1';
end;

{ The desktop UI needs the Microsoft Edge WebView2 Runtime. It ships
  with Windows 11 and most updated Windows 10 machines; warn (without
  blocking) when it is missing so the user knows what to install. }
function WebView2Installed: Boolean;
var
  Version: String;
begin
  Result :=
    RegQueryStringValue(HKLM,
      'SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}',
      'pv', Version) or
    RegQueryStringValue(HKCU,
      'SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}',
      'pv', Version);
  Result := Result and (Version <> '') and (Version <> '0.0.0.0');
end;

function InitializeSetup: Boolean;
begin
  Result := True;
  if not WebView2Installed then
    Result := MsgBox(
      'The Microsoft Edge WebView2 Runtime was not found. Duru VPN needs it to show its window.' + #13#10 + #13#10 +
      'Install it free from https://developer.microsoft.com/microsoft-edge/webview2/ and then run this setup again, or choose OK to install Duru VPN anyway.',
      mbConfirmation, MB_OKCANCEL) = IDOK;
end;

{ Settings, profiles and engine state live in the user profile, outside
  the install folder, so uninstalling never removes them silently. Ask
  once, default to keeping them, and never ask in silent mode. }
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Home: String;
  Paths: array[0..3] of String;
  I: Integer;
begin
  if (CurUninstallStep <> usPostUninstall) or UninstallSilent then
    Exit;
  Home := GetEnv('LOCALAPPDATA');
  if Home = '' then
    Exit;
  Paths[0] := Home + '\.config\duru-vpn';
  Paths[1] := Home + '\.local\share\duru-vpn';
  Paths[2] := Home + '\.config\torbor';
  Paths[3] := Home + '\DuruVPN';
  if MsgBox(
      'Remove your Duru VPN settings, profiles and saved servers as well?' + #13#10 + #13#10 +
      'Choose No to keep them for a future reinstall. This cannot be undone.',
      mbConfirmation, MB_YESNO or MB_DEFBUTTON2) <> IDYES then
    Exit;
  for I := 0 to 3 do
    if DirExists(Paths[I]) then
      DelTree(Paths[I], True, True, True);
end;
