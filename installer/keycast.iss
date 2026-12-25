; Inno Setup script for KeyCast — produces keycast-<version>-setup.exe.
;
; Build (from the repo root, after `cargo build --release`):
;   iscc /DMyAppVersion=0.4.0 installer\keycast.iss
; or just `iscc installer\keycast.iss` to use the default version below.
; dist.ps1 -Installer does this for you, and release.yml builds it in CI.

#ifndef MyAppVersion
  #define MyAppVersion "0.4.0"
#endif
#define MyAppName "KeyCast"
#define MyAppPublisher "Yeferson Cordoba"
#define MyAppURL "https://github.com/yefersoncm/keycast-rs"
#define MyAppExeName "keycast.exe"

[Setup]
; Keep this AppId STABLE across versions so upgrades replace in place.
AppId={{B7A3F1C2-9D4E-4A6B-8C5F-2E1D0A9B8C7D}
AppMutex=Local\KeyCast.Overlay.SingleInstance.v1
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}
AppUpdatesURL={#MyAppURL}/releases
DefaultDirName={autopf}\{#MyAppName}
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
LicenseFile=..\LICENSE
OutputDir=..\target\dist
OutputBaseFilename=keycast-{#MyAppVersion}-setup
SetupIconFile=..\assets\keycast.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
; KeyCast needs no administrator rights (asInvoker), so install per-user — no UAC
; prompt, and {autopf} resolves to %LocalAppData%\Programs.
PrivilegesRequired=lowest

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "startup"; Description: "Start {#MyAppName} when I sign in to Windows"; GroupDescription: "Startup:"; Flags: unchecked

[Files]
Source: "..\target\release\{#MyAppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md";    DestDir: "{app}"; Flags: ignoreversion isreadme
Source: "..\PRIVACY.md";   DestDir: "{app}"; Flags: ignoreversion
Source: "..\CHANGELOG.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE";      DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"
Name: "{group}\{cm:UninstallProgram,{#MyAppName}}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Registry]
; Optional start-with-Windows. Uses the SAME HKCU Run value name ("KeyCast") and
; quoted-path format as the in-app Settings → General toggle, so the two stay in
; sync; removed on uninstall.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "KeyCast"; ValueData: """{app}\{#MyAppExeName}"""; Flags: uninsdeletevalue; Tasks: startup
; Always remove the Run entry on uninstall, even if the "startup" task was not
; checked during install (the user may have enabled it later from Settings).
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "KeyCast"; Flags: dontcreatekey uninsdeletevalue

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#MyAppName}}"; Flags: nowait postinstall skipifsilent
