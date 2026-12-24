#ifndef MdenVersion
  #error Provide MdenVersion with /DMdenVersion=<version>
#endif

#if Exec("python.exe", "scripts/update-third-party-licenses.py", SourcePath + "..\..", 1, SW_HIDE) != 0
  #error Third-party license generation failed. Run python scripts/update-third-party-licenses.py for details.
#endif

[Setup]
AppId=Mden.Markdown
AppName=MDen
AppVersion={#MdenVersion}
DefaultDirName={localappdata}\Programs\Mden
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.22000
ChangesAssociations=yes
SetupIconFile=..\..\assets\icons\mden\mden.ico
UninstallDisplayIcon={app}\mden.exe
OutputDir=..\..\target\dist
OutputBaseFilename=mden-{#MdenVersion}-windows-x64
Compression=lzma2
SolidCompression=yes

[Files]
Source: "..\..\licenses\dependencies\THIRD-PARTY-NOTICES.md"; DestDir: "{app}\licenses"; Flags: ignoreversion
Source: "..\..\target\release\mden.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\..\assets\fonts\inter\OFL.txt"; DestDir: "{app}\licenses"; DestName: "Inter-OFL.txt"; Flags: ignoreversion
Source: "..\..\assets\fonts\jetbrains-mono\OFL.txt"; DestDir: "{app}\licenses"; DestName: "JetBrainsMono-OFL.txt"; Flags: ignoreversion
Source: "..\..\assets\fonts\newcm\GUST-FONT-LICENSE.txt"; DestDir: "{app}\licenses"; DestName: "NewComputerModern-GUST-FONT-LICENSE.txt"; Flags: ignoreversion
Source: "..\..\assets\math\mitex\LICENSE"; DestDir: "{app}\licenses"; DestName: "MiTeX-LICENSE.txt"; Flags: ignoreversion
Source: "..\..\assets\icons\lucide\LICENSE"; DestDir: "{app}\licenses"; DestName: "Lucide-LICENSE.txt"; Flags: ignoreversion
Source: "..\..\crates\mden-syntax\notices\*.txt"; DestDir: "{app}\licenses"; Flags: ignoreversion
Source: "..\..\crates\mden-syntax\notices\two-face-NOTICES.md"; DestDir: "{app}\licenses"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\MDen"; Filename: "{app}\mden.exe"

[Registry]
Root: HKA; Subkey: "Software\Classes\.md\OpenWithProgids"; ValueType: string; ValueName: "Mden.Markdown"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\.markdown\OpenWithProgids"; ValueType: string; ValueName: "Mden.Markdown"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Mden.Markdown"; ValueType: string; ValueData: "Markdown document"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Mden.Markdown\DefaultIcon"; ValueType: string; ValueData: "{app}\mden.exe,0"
Root: HKA; Subkey: "Software\Classes\Mden.Markdown\shell\open\command"; ValueType: string; ValueData: """{app}\mden.exe"" ""%1"""
