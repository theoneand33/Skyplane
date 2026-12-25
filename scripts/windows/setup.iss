; The setup program of Skyplane, made by build-setup.ts. It installs for the current user, so Windows asks for no
; administrator.

#define Id "io.github.theoneand33.Skyplane"

[Setup]
; Never changes, since Windows finds an older copy by it.
AppId={#Id}
AppName=Skyplane
AppVersion={#Version}
AppVerName=Skyplane {#Version}
AppPublisher=Skyplane
AppPublisherURL=https://github.com/theoneand33/Skyplane
VersionInfoVersion={#NumericVersion}
PrivilegesRequired=lowest
DefaultDirName={autopf}\Skyplane
DisableProgramGroupPage=yes
DisableDirPage=auto
LicenseFile={#Stage}\LICENSE.txt
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; The first Windows whose windows can stay out of the pictures of the screen.
MinVersion=10.0.19041
SetupIconFile={#Icon}
UninstallDisplayIcon={app}\Skyplane.exe
UninstallDisplayName=Skyplane
WizardStyle=modern
; Both programs are the same but for a few bytes.
Compression=lzma2/max
SolidCompression=yes
OutputDir={#Output}
OutputBaseFilename={#Name}
; A running copy ends before it is replaced.
CloseApplications=force
RestartApplications=no

[Files]
Source: "{#Stage}\*"; DestDir: "{app}"; Flags: recursesubdirs ignoreversion

[InstallDelete]
; Libraries that a newer version no longer has would still be loaded.
Type: files; Name: "{app}\*.dll"

[Icons]
; Notifications need a shortcut with the program's id.
Name: "{autoprograms}\Skyplane"; Filename: "{app}\Skyplane.exe"; AppUserModelID: "{#Id}"

[Run]
Filename: "{app}\Skyplane.exe"; Description: "Start Skyplane"; Flags: nowait postinstall skipifsilent
; Skyplane runs the setup program with /start=1 to update itself.
Filename: "{app}\Skyplane.exe"; Flags: nowait; Check: IsUpdate

[Code]
function IsUpdate: Boolean;
begin
  Result := ExpandConstant('{param:start|0}') = '1';
end;

[UninstallRun]
; Windows does not remove a program that is running.
Filename: "{sys}\taskkill.exe"; Parameters: "/f /im Skyplane.exe"; Flags: runhidden; RunOnceId: "End"
