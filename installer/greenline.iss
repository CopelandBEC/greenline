; Inno Setup script for the Windows installer. Built by .github/workflows/build.yml:
;   iscc /DAppVersion=2.3.0-rc.2 /DAppNumVersion=2.3.0 installer\greenline.iss
; Per-user install (no admin rights needed).
; The app was called Redline before 1.3. AppId is unchanged so this upgrades
; that install; [InstallDelete] and the deletekey entries clear its leftovers.

#ifndef AppVersion
  #define AppVersion "2.3.0-rc.2"
#endif
; Release builds pass /DSign and /Sartifact=<command> (see installer/sign.ps1)
; so the setup program and the uninstaller it writes are code-signed.
; Windows file versions are numbers only: the version without a pre-release tag.
#ifndef AppNumVersion
  #define AppNumVersion "2.3.0"
#endif

[Setup]
AppId={{9CD48A8B-E8E2-417B-BF40-2016BFE2F448}
AppName=Greenline
AppVersion={#AppVersion}
AppVerName=Greenline {#AppVersion}
AppPublisher=Copeland Building Envelope Consulting, Inc.
AppPublisherURL=https://github.com/CopelandBEC/greenline
AppCopyright=Copyright (c) 2026 Copeland Building Envelope Consulting, Inc.
VersionInfoVersion={#AppNumVersion}
DefaultDirName={localappdata}\Programs\Greenline
UsePreviousAppDir=no
DefaultGroupName=Greenline
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=Greenline-{#AppVersion}-setup
SetupIconFile=..\assets\greenline.ico
UninstallDisplayIcon={app}\greenline.exe
UninstallDisplayName=Greenline {#AppVersion}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ChangesAssociations=yes
ChangesEnvironment=yes
CloseApplications=yes
#ifdef Sign
SignTool=artifact
SignedUninstaller=yes
#endif

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; Flags: unchecked
Name: "openwith"; Description: "Add Greenline to ""Open with"" for PDF files (does not change your default PDF app)"
Name: "addtopath"; Description: "Add greenline-cli (the command line for agents and scripts) to your PATH"

[Files]
Source: "..\target\release\greenline.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\release\greenline-cli.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\vendor\pdfium.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\vendor\PDFIUM-LICENSE"; DestDir: "{app}\licenses"; Flags: ignoreversion skipifsourcedoesntexist
Source: "..\LICENSE-MIT"; DestDir: "{app}\licenses"; DestName: "Greenline-LICENSE-MIT.txt"; Flags: ignoreversion
Source: "..\LICENSE-APACHE"; DestDir: "{app}\licenses"; DestName: "Greenline-LICENSE-APACHE.txt"; Flags: ignoreversion
Source: "..\THIRD-PARTY-LICENSES.html"; DestDir: "{app}\licenses"; Flags: ignoreversion
Source: "..\assets\fonts\OFL.txt"; DestDir: "{app}\licenses"; DestName: "Montserrat-OFL.txt"; Flags: ignoreversion
Source: "..\assets\dict\LICENSE-SCOWL.txt"; DestDir: "{app}\licenses"; DestName: "en_US-dictionary-SCOWL.txt"; Flags: ignoreversion

[InstallDelete]
Type: filesandordirs; Name: "{localappdata}\Programs\Redline"
Type: files; Name: "{autoprograms}\Redline.lnk"
Type: files; Name: "{autodesktop}\Redline.lnk"

[Icons]
Name: "{autoprograms}\Greenline"; Filename: "{app}\greenline.exe"
Name: "{autodesktop}\Greenline"; Filename: "{app}\greenline.exe"; Tasks: desktopicon

[Registry]
; Redline's "Open with" entries.
Root: HKA; Subkey: "Software\Classes\Redline.PDF"; Flags: deletekey
Root: HKA; Subkey: "Software\Classes\.pdf\OpenWithProgids"; ValueName: "Redline.PDF"; Flags: deletevalue
Root: HKA; Subkey: "Software\Classes\Applications\redline.exe"; Flags: deletekey
; "Open with" registration only; the user's default PDF viewer is left alone.
Root: HKA; Subkey: "Software\Classes\Greenline.PDF"; ValueType: string; ValueData: "PDF document"; Flags: uninsdeletekey; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Greenline.PDF\DefaultIcon"; ValueType: string; ValueData: "{app}\greenline.exe,0"; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Greenline.PDF\shell\open\command"; ValueType: string; ValueData: """{app}\greenline.exe"" ""%1"""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\.pdf\OpenWithProgids"; ValueType: string; ValueName: "Greenline.PDF"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\greenline.exe"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "Greenline"; Flags: uninsdeletekey; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\greenline.exe\SupportedTypes"; ValueType: string; ValueName: ".pdf"; ValueData: ""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\greenline.exe\shell\open\command"; ValueType: string; ValueData: """{app}\greenline.exe"" ""%1"""; Tasks: openwith

; The user's PATH gains the install folder (for greenline-cli). The marker comes first, while
; NeedsAddPath still sees the old PATH, so the uninstaller only takes out an entry it added.
Root: HKCU; Subkey: "Software\Greenline"; ValueType: dword; ValueName: "AddedToPath"; ValueData: 1; Check: NeedsAddPath(ExpandConstant('{app}')); Tasks: addtopath; Flags: uninsdeletekey
Root: HKCU; Subkey: "Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}"; Check: NeedsAddPath(ExpandConstant('{app}')); Tasks: addtopath

[Code]
function NeedsAddPath(Dir: string): Boolean;
var
  Path: string;
begin
  if not RegQueryStringValue(HKCU, 'Environment', 'Path', Path) then
    Path := '';
  Result := Pos(';' + Uppercase(Dir) + ';', ';' + Uppercase(Path) + ';') = 0;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Path, Dir: string;
  P: Integer;
  Added: Cardinal;
begin
  // Before the uninstaller removes its registry entries, the marker among them.
  if CurUninstallStep <> usUninstall then
    exit;
  if not RegQueryDWordValue(HKCU, 'Software\Greenline', 'AddedToPath', Added) or (Added <> 1) then
    exit;
  if not RegQueryStringValue(HKCU, 'Environment', 'Path', Path) then
    exit;
  Dir := ExpandConstant('{app}');
  P := Pos(';' + Uppercase(Dir) + ';', ';' + Uppercase(Path) + ';');
  if P = 0 then
    exit;
  // P indexes ';' + Path, so the folder starts at P in Path; take one ';' with it.
  Delete(Path, P, Length(Dir));
  if (P <= Length(Path)) and (Path[P] = ';') then
    Delete(Path, P, 1)
  else if (P > 1) and (Path[P - 1] = ';') then
    Delete(Path, P - 1, 1);
  RegWriteExpandStringValue(HKCU, 'Environment', 'Path', Path);
end;

[Run]
Filename: "{app}\greenline.exe"; Description: "Launch Greenline"; Flags: nowait postinstall skipifsilent
