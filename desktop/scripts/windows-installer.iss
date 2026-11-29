; Built by package-windows.ps1 with Inno Setup 6.
#ifndef AppVersion
  #error AppVersion is required
#endif
#ifndef AppNumericVersion
  #error AppNumericVersion is required
#endif
#ifndef BuildDir
  #error BuildDir is required
#endif
#ifndef ProjectDir
  #error ProjectDir is required
#endif

[Setup]
AppId={{CB72436D-3607-4406-974C-AC7BDA13D032}
AppName=Naro
AppVersion={#AppVersion}
AppVerName=Naro {#AppVersion}
AppPublisher=Naro
AppPublisherURL=https://naro.chat
AppSupportURL=https://github.com/RichieLuo/narolink/issues
AppUpdatesURL=https://github.com/RichieLuo/narolink/releases
DefaultDirName={localappdata}\Programs\Naro
DefaultGroupName=Naro
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#BuildDir}
OutputBaseFilename=Naro-{#AppVersion}-Windows-x86_64-Setup
SetupIconFile={#ProjectDir}\desktop\assets\narolink.ico
UninstallDisplayIcon={app}\Naro.exe
LicenseFile={#ProjectDir}\LICENSE
VersionInfoVersion={#AppNumericVersion}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#BuildDir}\Naro.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Naro"; Filename: "{app}\Naro.exe"
Name: "{autodesktop}\Naro"; Filename: "{app}\Naro.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\Naro.exe"; Description: "{cm:LaunchProgram,Naro}"; Flags: nowait postinstall skipifsilent
