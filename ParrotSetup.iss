#define MyAppName "Parrot Browser"
#define MyAppVersion "1.12.0"
#define MyAppPublisher "Parrot"
#define MyAppURL "https://github.com/TRYN28/Parrot-Desktop"
#define MyAppExeName "Parrot.exe"

[Setup]
AppId={{8E2D7A41-4F3C-4B89-9D1A-512B7F98C310}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}
AppUpdatesURL={#MyAppURL}
DefaultDirName={localappdata}\Programs\Parrot
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=.
OutputBaseFilename=Parrot-Setup-v{#MyAppVersion}
SetupIconFile=assets\parrot.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
WizardStyle=modern
WizardResizable=no
WizardImageFile=assets\wizard_banner.bmp
WizardSmallImageFile=assets\wizard_small.bmp
Compression=lzma2/fast
SolidCompression=yes

[Languages]
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "target\release\parrot_desktop.exe"; DestDir: "{app}"; DestName: "Parrot.exe"; Flags: ignoreversion
Source: "assets\WebView2Loader.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "assets\parrot.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "assets\bin\yt-dlp.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "assets\bin\ffmpeg.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\parrot.ico"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\parrot.ico"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Classes\ParrotHTML\shell\open\command"; ValueType: string; ValueData: """{app}\{#MyAppExeName}"" ""%1"""; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Parrot\Capabilities\URLAssociations"; ValueType: string; ValueName: "https"; ValueData: "ParrotHTML"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Parrot\Capabilities\URLAssociations"; ValueType: string; ValueName: "http"; ValueData: "ParrotHTML"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "Parrot"; ValueData: "Software\Clients\StartMenuInternet\Parrot\Capabilities"; Flags: uninsdeletevalue

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent
