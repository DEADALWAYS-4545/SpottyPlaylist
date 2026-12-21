; SpottyPlaylist — Inno Setup 6 Installer Script
; Compiles a standalone 64-bit Windows setup executable with zero external dependencies
; (no WebView2, no OpenSSL, no VCRedist downloader required).

#ifndef MyAppVersion
  #define MyAppVersion "0.1.0"
#endif

#define MyAppName "SpottyPlaylist"
#define MyAppPublisher "SpottyPlaylist Contributors"
#define MyAppExeName "SpottyPlaylist.exe"
#define MyAppDataDir "{localappdata}\CommunityPlaylistManager"
; Must match `SINGLE_INSTANCE_MUTEX_NAME` in `src/instance.rs`.
#define MyAppMutex "Local\SpottyPlaylist_SingleInstance"

[Setup]
AppId={{B3F5E4A1-8E6C-4C1B-9A2D-7F1E4C9B8A30}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppMutex={#MyAppMutex}
DefaultDirName={autopf}\{#MyAppName}
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=admin
PrivilegesRequiredOverridesAllowed=dialog
AllowNoIcons=yes
OutputDir=..\dist
OutputBaseFilename=SpottyPlaylist-Setup-{#MyAppVersion}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
UninstallDisplayName={#MyAppName}
UninstallDisplayIcon={app}\{#MyAppExeName}
VersionInfoVersion={#MyAppVersion}
VersionInfoProductName={#MyAppName}
VersionInfoDescription={#MyAppName} Setup
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\target\release\{#MyAppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion isreadme

[Icons]
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{app}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent

[Code]
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  DataPath: String;
  Answer: Integer;
begin
  // Preserve user data (`playlist_history.db`, WAL files, DPAPI-protected tokens) by default.
  // Only delete if the user explicitly confirms in an interactive uninstall.
  if (CurUninstallStep = usPostUninstall) and (not UninstallSilent) then
  begin
    DataPath := ExpandConstant('{#MyAppDataDir}');
    if DirExists(DataPath) then
    begin
      Answer := MsgBox(
        'Do you also want to permanently delete your local SpottyPlaylist data?' + #13#10 + #13#10 +
        'Folder: ' + DataPath + #13#10 + #13#10 +
        'This includes your song history database, routing rules, and saved credentials.' + #13#10 +
        'Choose "No" to keep your data for future reinstalls.',
        mbConfirmation,
        MB_YESNO or MB_DEFBUTTON2
      );
      if Answer = IDYES then
      begin
        DelTree(DataPath, True, True, True);
      end;
    end;
  end;
end;
