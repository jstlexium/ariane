; Installateur d'Ariane (Inno Setup 6), pour l'utilisateur courant, sans droits administrateur.
; Compiler après `cargo build --release` et la copie de l'exécutable dans dist :
;   ISCC installer\ariane.iss

#define Version "0.1.0"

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

[Files]
Source: "..\dist\Ariane.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\Ariane"; Filename: "{app}\Ariane.exe"
Name: "{userdesktop}\Ariane"; Filename: "{app}\Ariane.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\Ariane.exe"; Description: "Lancer Ariane"; Flags: nowait postinstall skipifsilent
