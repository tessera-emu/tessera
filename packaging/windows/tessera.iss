; The Windows installer, built with Inno Setup 6 by the release workflow:
;
;   iscc /DChannel=stable /DVersion=0.2.0 /DNumbers=0.2.0 /DArch=x64 ^
;        /DExe=target\release\tessera.exe /DOutputName=tessera-0.2.0-windows-x64-setup ^
;        /DLicenses=dist\licenses\desktop ^
;        /Odist packaging\windows\tessera.iss
;
; It installs for the current user only (no admin prompt) into
; %LOCALAPPDATA%\Programs\<name>, with a Start menu shortcut that carries the
; channel's AppUserModelID (the same id the app sets at start, so pinned and
; running windows share one taskbar button) and an uninstaller in Settings >
; Apps. Each channel has its own AppId, so Stable, Beta and Dev install side
; by side, and a newer version of a channel installs over the older one.
; Uninstalling leaves settings, saves and the library alone.

#ifndef Channel
  #error Give /DChannel=stable, beta or dev
#endif
#ifndef Version
  #error Give /DVersion, the full version (0.2.0-beta.1)
#endif
#ifndef Numbers
  #error Give /DNumbers, the version's numbers alone (0.2.0)
#endif
#ifndef Arch
  #error Give /DArch=x64 or arm64
#endif
#ifndef Exe
  #error Give /DExe, the path to tessera.exe
#endif
#ifndef OutputName
  #define OutputName "tessera-setup"
#endif
; LICENSE.txt and THIRD-PARTY-LICENSES.txt go beside tessera.exe when
; /DLicenses names their folder (packaging/stage.sh licenses).

#if Channel == "stable"
  #define Name "Tessera"
  #define AumId "TesseraEmu.Tessera"
  #define Id "{{B99EC392-7A7F-493D-B80E-501599B17D51}"
#elif Channel == "beta"
  #define Name "Tessera Beta"
  #define AumId "TesseraEmu.Tessera.Beta"
  #define Id "{{498E046C-08F5-48DB-801D-BCBF0ABF9822}"
#elif Channel == "dev"
  #define Name "Tessera Dev"
  #define AumId "TesseraEmu.Tessera.Dev"
  #define Id "{{CC17A61E-007D-4D81-83E8-65E5F5A146AC}"
#else
  #error Channel must be stable, beta or dev
#endif

[Setup]
AppId={#Id}
AppName={#Name}
AppVersion={#Version}
AppVerName={#Name} {#Version}
AppPublisher=Tessera
AppPublisherURL=https://github.com/tessera-emu/tessera
AppSupportURL=https://github.com/tessera-emu/tessera/issues
AppUpdatesURL=https://github.com/tessera-emu/tessera/releases
AppCopyright=Tessera contributors, GPL-3.0-or-later
VersionInfoVersion={#Numbers}.0
VersionInfoProductName={#Name}
VersionInfoDescription={#Name} installer
; Per user: no admin prompt; {autopf} is %LOCALAPPDATA%\Programs.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
DefaultDirName={autopf}\{#Name}
DisableDirPage=auto
DefaultGroupName={#Name}
DisableProgramGroupPage=yes
UninstallDisplayName={#Name}
UninstallDisplayIcon={app}\tessera.exe
SetupIconFile=..\..\assets\icons\{#Channel}\tessera.ico
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
OutputBaseFilename={#OutputName}
; Close a running Tessera before replacing it.
CloseApplications=yes
#if Arch == "arm64"
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#else
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#endif
MinVersion=10.0

[Files]
Source: "{#Exe}"; DestDir: "{app}"; DestName: "tessera.exe"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion
#ifdef Licenses
Source: "{#Licenses}\*.txt"; DestDir: "{app}"; Flags: ignoreversion
#endif

[Icons]
Name: "{autoprograms}\{#Name}"; Filename: "{app}\tessera.exe"; AppUserModelID: "{#AumId}"; Comment: "Play your games"
Name: "{autodesktop}\{#Name}"; Filename: "{app}\tessera.exe"; AppUserModelID: "{#AumId}"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Run]
Filename: "{app}\tessera.exe"; Description: "{cm:LaunchProgram,{#Name}}"; Flags: nowait postinstall skipifsilent
