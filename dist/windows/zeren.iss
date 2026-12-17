#ifndef AppVersion
  #error AppVersion must be defined (/DAppVersion=x.y.z)
#endif
#ifndef Arch
  #error Arch must be defined (/DArch=x86_64 or /DArch=aarch64)
#endif
#ifndef PackageDir
  #error PackageDir must be defined (/DPackageDir=<staged package directory>)
#endif
#ifndef OutputDir
  #define OutputDir "."
#endif
#ifndef FileVersion
  #define FileVersion AppVersion
#endif

#if Arch == "aarch64"
  #define ArchAllowed "arm64"
#else
  #define ArchAllowed "x64compatible"
#endif

[Setup]
AppId={{AD5DEC34-E254-467B-8F24-8127EBAF4DA6}
AppName=Zeren
AppVersion={#AppVersion}
AppVerName=Zeren {#AppVersion}
AppPublisher=Zeren
AppPublisherURL=https://github.com/femboypuppy/zeren
AppSupportURL=https://github.com/femboypuppy/zeren/issues
AppUpdatesURL=https://github.com/femboypuppy/zeren/releases
VersionInfoVersion={#FileVersion}
PrivilegesRequired=lowest
DefaultDirName={autopf}\Zeren
DisableProgramGroupPage=yes
DisableDirPage=no
DisableReadyPage=no
ArchitecturesAllowed={#ArchAllowed}
ArchitecturesInstallIn64BitMode={#ArchAllowed}
MinVersion=10.0
OutputDir={#OutputDir}
OutputBaseFilename=zeren-{#AppVersion}-windows-{#Arch}-setup
SetupIconFile=zeren.ico
UninstallDisplayIcon={app}\zeren.exe
UninstallDisplayName=Zeren
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
CloseApplications=yes
RestartApplications=no
; Inno Setup 6.7+ turns on Windows' RedirectionGuard for Setup, and a
; per-user Setup passes it to the zeren.exe it opens from the finish page,
; then to the engine and every agent. None of them can then follow a junction
; or symlink the user made, such as skills linked into ~/.claude/skills
; (error 448, "untrusted mount point"), and in-app updates keep it.
RedirectionGuard=no

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#PackageDir}\zeren.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#PackageDir}\zeren-update.json"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#PackageDir}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#PackageDir}\THIRD_PARTY_NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#PackageDir}\licenses\*"; DestDir: "{app}\licenses"; Flags: ignoreversion recursesubdirs createallsubdirs
#ifdef Zgx
Source: "{#PackageDir}\beta\*"; DestDir: "{app}\beta"; Flags: ignoreversion recursesubdirs createallsubdirs
#endif

[Icons]
Name: "{autoprograms}\Zeren"; Filename: "{app}\zeren.exe"
Name: "{autodesktop}\Zeren"; Filename: "{app}\zeren.exe"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Classes\zeren"; ValueType: string; ValueName: ""; ValueData: "URL:Zeren"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\zeren"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""
Root: HKCU; Subkey: "Software\Classes\zeren\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\zeren.exe"",0"
Root: HKCU; Subkey: "Software\Classes\zeren\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zeren.exe"" ""%1"""
Root: HKCU; Subkey: "Software\Classes\zeron"; ValueType: string; ValueName: ""; ValueData: "URL:Zeren"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\zeron"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""
Root: HKCU; Subkey: "Software\Classes\zeron\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\zeren.exe"",0"
Root: HKCU; Subkey: "Software\Classes\zeron\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\zeren.exe"" ""%1"""

[Run]
Filename: "{app}\zeren.exe"; Description: "{cm:LaunchProgram,Zeren}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: files; Name: "{app}\zeren.exe.old"
Type: files; Name: "{app}\.zeren-update-incoming.exe"
Type: filesandordirs; Name: "{app}\.zeren-update-*"
Type: files; Name: "{app}\.zeren-completing.lock"
Type: files; Name: "{app}\zeren-version"
Type: filesandordirs; Name: "{app}\beta"
