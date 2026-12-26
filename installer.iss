[Setup]
AppName=RustyFiles
AppVersion=1.3.3
DefaultDirName={autopf}\RustyFiles
DefaultGroupName=RustyFiles
OutputDir=target\release
OutputBaseFilename=RustyFiles-Setup
Compression=lzma2
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
WizardStyle=modern

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Additional icons:"
Name: "firewall"; Description: "Allow RustyFiles & Device Sync through Windows Firewall (Private network)"; GroupDescription: "Permissions & Network:"
Name: "autostart"; Description: "Start RustyFiles automatically with Windows"; GroupDescription: "Startup:"; Flags: unchecked

[Files]
Source: "target\release\rustyfiles.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\RustyFiles"; Filename: "{app}\rustyfiles.exe"
Name: "{autodesktop}\RustyFiles"; Filename: "{app}\rustyfiles.exe"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "RustyFiles"; ValueData: """{app}\rustyfiles.exe"""; Flags: uninsdeletevalue; Tasks: autostart

[Run]
Filename: "netsh"; Parameters: "advfirewall firewall add rule name=""RustyFiles Device Sync TCP"" dir=in action=allow protocol=TCP localport=45800 profile=private"; Flags: runhidden; Tasks: firewall
Filename: "netsh"; Parameters: "advfirewall firewall add rule name=""RustyFiles Device Sync UDP"" dir=in action=allow protocol=UDP localport=45801 profile=private"; Flags: runhidden; Tasks: firewall
Filename: "netsh"; Parameters: "advfirewall firewall add rule name=""RustyFiles Web Share"" dir=in action=allow protocol=TCP localport=8080 profile=private"; Flags: runhidden; Tasks: firewall
Filename: "{app}\rustyfiles.exe"; Description: "Launch RustyFiles"; Flags: nowait postinstall skipifsilent
