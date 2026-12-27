; Installateur d'Ariane (Inno Setup 6), pour l'utilisateur courant, sans droits administrateur.
; Compiler après `cargo build --release` et la copie de l'exécutable dans dist :
;   ISCC installer\ariane.iss

#define Version "0.2.0"
#define WinE "Software\Classes\CLSID\{{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow"
#define WinECode StringChange(WinE, "{{", "{")

[Setup]
; Ne jamais changer AppId : les mises à jour retrouvent l'installation avec lui.
AppId={{530B28C1-51AF-4D2B-B9D6-2045E81353B4}
AppName=Ariane
AppVersion={#Version}
AppVerName=Ariane {#Version}
VersionInfoVersion={#Version}
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\Ariane
DisableProgramGroupPage=yes
DisableDirPage=auto
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19041
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\Ariane.exe
UninstallDisplayName=Ariane
OutputDir=..\dist
OutputBaseFilename=Ariane-installation
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern

[Languages]
Name: "fr"; MessagesFile: "compiler:Languages\French.isl"

[Tasks]
Name: "desktopicon"; Description: "Créer un raccourci sur le Bureau"; GroupDescription: "Raccourcis :"
Name: "wine"; Description: "Ouvrir Ariane avec Win+E, à la place de l'Explorateur"; GroupDescription: "Raccourcis :"; Flags: unchecked

[Files]
Source: "..\dist\Ariane.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\Ariane"; Filename: "{app}\Ariane.exe"
Name: "{userdesktop}\Ariane"; Filename: "{app}\Ariane.exe"; Tasks: desktopicon

; La même clé que le réglage « Ouvrir Ariane avec Win+E » (core\src\win.rs).
[Registry]
Root: HKCU; Subkey: "{#WinE}\command"; ValueType: string; ValueName: "DelegateExecute"; ValueData: ""; Tasks: wine
Root: HKCU; Subkey: "{#WinE}\command"; ValueType: string; ValueData: """{app}\Ariane.exe"""; Tasks: wine

[Run]
Filename: "{app}\Ariane.exe"; Description: "Lancer Ariane"; Flags: nowait postinstall skipifsilent

[Code]
// Win+E ne doit pas rester sur un programme parti, mais celui d'un autre explorateur ne se touche pas.
procedure CurUninstallStepChanged(Step: TUninstallStep);
var
  Command: String;
begin
  if (Step = usUninstall) and RegQueryStringValue(HKCU, '{#WinECode}\command', '', Command)
    and (CompareText(Command, '"' + ExpandConstant('{app}') + '\Ariane.exe"') = 0) then
    RegDeleteKeyIncludingSubkeys(HKCU, '{#WinECode}');
end;
