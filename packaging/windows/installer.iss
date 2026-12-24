; The installer for GitHub releases (Inno Setup 6). Built by tool/package_windows.ps1, which
; passes Version, Files and Out. Installs for the current user, so it needs no admin rights.
; Uninstalling leaves the photo library in %LOCALAPPDATA%\OpenTimelapser alone.
; AppMutex is held by the app while it is open (app/windows/runner/main.cpp), so both setup and
; uninstall ask to close it first.
[Setup]
AppId={{7A0D5E0C-5B0B-4B7E-9C57-2D6C1B1C3F60}
AppMutex=OpenTimelapser
AppName=Open Timelapser
AppVersion={#Version}
AppPublisher=Erwin Ried
AppPublisherURL=https://github.com/eried/open-timelapser
DefaultDirName={autopf}\Open Timelapser
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19041
LicenseFile={#Files}\LICENSE
SetupIconFile=..\..\app\windows\runner\resources\app_icon.ico
UninstallDisplayIcon={app}\opentimelapser.exe
OutputDir={#Out}
OutputBaseFilename=OpenTimelapser-{#Version}-windows-x64-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern

[Tasks]
Name: desktopicon; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "{#Files}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{autoprograms}\Open Timelapser"; Filename: "{app}\opentimelapser.exe"
Name: "{autodesktop}\Open Timelapser"; Filename: "{app}\opentimelapser.exe"; Tasks: desktopicon

; Where the window was.
[Registry]
Root: HKCU; Subkey: "Software\Open Timelapser"; Flags: uninsdeletekey

[Run]
Filename: "{app}\opentimelapser.exe"; Description: "{cm:LaunchProgram,Open Timelapser}"; Flags: nowait postinstall skipifsilent
