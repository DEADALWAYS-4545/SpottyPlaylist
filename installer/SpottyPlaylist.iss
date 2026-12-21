; SpottyPlaylist — Inno Setup 6 Installer Script
; Compiles a standalone 64-bit Windows setup executable with:
;   - Fresh Install (new machines)
;   - Update Mode (upgrades existing install while preserving all user data & shortcuts)
;   - Repair Mode (reinstalls files & repairs shortcuts without touching user data)
;   - Uninstall option (runs registered uninstaller; preserves SQLite data by default)
; Zero external dependencies (no WebView2, no OpenSSL, no VCRedist downloader required).

#ifndef MyAppVersion
  #define MyAppVersion "0.1.4"
#endif
#ifndef MyAppNumericVersion
  #define MyAppNumericVersion "0.1.4.0"
#endif

#define MyAppName "SpottyPlaylist"
#define MyAppPublisher "SpottyPlaylist Contributors"
#define MyAppExeName "SpottyPlaylist.exe"
#define MyAppDataDir "{localappdata}\CommunityPlaylistManager"
#define MyAppId "{{B3F5E4A1-8E6C-4C1B-9A2D-7F1E4C9B8A30}"
#define MyAppUninstallRegKey "SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{B3F5E4A1-8E6C-4C1B-9A2D-7F1E4C9B8A30}_is1"
; Must match `SINGLE_INSTANCE_MUTEX_NAME` in `src/instance.rs`.
#define MyAppMutex "Local\SpottyPlaylist_SingleInstance"

[Setup]
AppId={#MyAppId}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppMutex={#MyAppMutex}
DefaultDirName={autopf}\{#MyAppName}
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
UsePreviousAppDir=yes
UsePreviousTasks=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=admin
PrivilegesRequiredOverridesAllowed=dialog
AllowNoIcons=yes
OutputDir=..\dist
OutputBaseFilename=SpottyPlaylist-Setup-{#MyAppVersion}
SetupIconFile=..\assets\spottyplaylist.ico
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
UninstallDisplayName={#MyAppName}
UninstallDisplayIcon={app}\{#MyAppExeName}
VersionInfoVersion={#MyAppNumericVersion}
VersionInfoProductName={#MyAppName}
VersionInfoDescription={#MyAppName} Setup (Install / Update / Repair)
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
; `ignoreversion` ensures Repair always restores clean application binaries.
Source: "..\target\release\{#MyAppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion isreadme
Source: "..\docs\SETUP_GUIDE.html"; DestDir: "{app}"; DestName: "SpottyPlaylist-Setup-Guide.html"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{app}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{app}"; Flags: nowait runasoriginaluser; Check: IsAppUpdate
Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{app}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent; Check: not IsAppUpdate

[Code]
var
  ExistingInstallFound: Boolean;
  ExistingVersion: String;
  ExistingUninstallExe: String;
  ExistingInstallDir: String;
  MaintenancePage: TInputOptionWizardPage;
  ClosingForUninstall: Boolean;
  AppUpdate: Boolean;

function IsAppUpdate(): Boolean;
begin
  Result := AppUpdate;
end;

function NextVersionPart(var S: String): Integer;
var
  DotPos: Integer;
  Part: String;
begin
  DotPos := Pos('.', S);
  if DotPos > 0 then
  begin
    Part := Copy(S, 1, DotPos - 1);
    Delete(S, 1, DotPos);
  end
  else
  begin
    Part := S;
    S := '';
  end;
  Result := StrToIntDef(Trim(Part), 0);
end;

procedure SplitSemVer(const Raw: String; var Core, Pre: String);
var
  PlusPos, DashPos: Integer;
begin
  Core := Trim(Raw);
  Pre := '';
  PlusPos := Pos('+', Core);
  if PlusPos > 0 then
    Core := Copy(Core, 1, PlusPos - 1);
  DashPos := Pos('-', Core);
  if DashPos > 0 then
  begin
    Pre := Copy(Core, DashPos + 1, Length(Core) - DashPos);
    Core := Copy(Core, 1, DashPos - 1);
  end;
end;

function ExtractPreReleaseNum(const Pre: String): Integer;
var
  DotPos: Integer;
begin
  DotPos := Pos('.', Pre);
  if DotPos > 0 then
    Result := StrToIntDef(Copy(Pre, DotPos + 1, Length(Pre) - DotPos), -1)
  else
    Result := -1;
end;

function CompareSemVer(const A, B: String): Integer;
var
  CoreA, CoreB, PreA, PreB: String;
  I, ValA, ValB, NumA, NumB: Integer;
begin
  Result := 0;
  SplitSemVer(A, CoreA, PreA);
  SplitSemVer(B, CoreB, PreB);
  for I := 0 to 2 do
  begin
    ValA := NextVersionPart(CoreA);
    ValB := NextVersionPart(CoreB);
    if ValA < ValB then begin Result := -1; Exit; end;
    if ValA > ValB then begin Result := 1; Exit; end;
  end;
  if (PreA = '') and (PreB <> '') then begin Result := 1; Exit; end;
  if (PreA <> '') and (PreB = '') then begin Result := -1; Exit; end;
  if (PreA <> '') and (PreB <> '') then
  begin
    NumA := ExtractPreReleaseNum(PreA);
    NumB := ExtractPreReleaseNum(PreB);
    if (NumA >= 0) and (NumB >= 0) and (NumA <> NumB) then
    begin
      if NumA < NumB then Result := -1 else Result := 1;
      Exit;
    end;
    if PreA < PreB then Result := -1
    else if PreA > PreB then Result := 1;
  end;
end;

function InitializeSetup(): Boolean;
var
  RootKey: Integer;
  Attempt: Integer;
begin
  // Released clients already use this filename but pass no command-line flags.
  AppUpdate := (ExpandConstant('{param:SPOTTYUPDATE|0}') = '1') or
    (Pos('spottyplaylist-update-', Lowercase(ExtractFileName(ExpandConstant('{srcexe}')))) = 1);
  if AppUpdate then
  begin
    // Allow the UI, database and worker to close before Setup checks AppMutex.
    // Leave the normal AppMutex prompt in place if shutdown stalls.
    for Attempt := 1 to 100 do
    begin
      if not CheckForMutexes('{#MyAppMutex}') then
        Break;
      Sleep(100);
    end;
  end;

  ExistingInstallFound := False;
  ExistingVersion := '';
  ExistingUninstallExe := '';
  ExistingInstallDir := '';
  ClosingForUninstall := False;

  RootKey := HKLM;
  if not RegKeyExists(RootKey, '{#MyAppUninstallRegKey}') then
    RootKey := HKCU;

  if RegKeyExists(RootKey, '{#MyAppUninstallRegKey}') then
  begin
    RegQueryStringValue(RootKey, '{#MyAppUninstallRegKey}', 'DisplayVersion', ExistingVersion);
    RegQueryStringValue(RootKey, '{#MyAppUninstallRegKey}', 'UninstallString', ExistingUninstallExe);
    RegQueryStringValue(RootKey, '{#MyAppUninstallRegKey}', 'InstallLocation', ExistingInstallDir);
    ExistingUninstallExe := RemoveQuotes(ExistingUninstallExe);
    ExistingInstallFound := (ExistingInstallDir <> '') or (ExistingUninstallExe <> '');
  end;

  Result := True;
end;

procedure InitializeWizard();
var
  Description: String;
  VerCmp: Integer;
begin
  if not ExistingInstallFound then
    Exit;

  if ExistingVersion <> '' then
    Description := 'SpottyPlaylist v' + ExistingVersion + ' is already installed on this computer. Choose how you want to continue (your songs, settings, and logins are always preserved for Update and Repair):'
  else
    Description := 'SpottyPlaylist is already installed on this computer. Choose how you want to continue (your songs, settings, and logins are always preserved for Update and Repair):';

  MaintenancePage := CreateInputOptionPage(
    wpWelcome,
    'Update, Repair, or Uninstall SpottyPlaylist',
    'An existing installation was detected.',
    Description,
    True,
    False
  );

  VerCmp := CompareSemVer(ExistingVersion, '{#MyAppVersion}');
  if VerCmp < 0 then
  begin
    MaintenancePage.Add('Update SpottyPlaylist to v{#MyAppVersion} (Recommended — keeps all data & settings)');
    MaintenancePage.Add('Repair installation (Reinstall v{#MyAppVersion} files & shortcuts)');
    MaintenancePage.Add('Uninstall SpottyPlaylist from this computer');
    MaintenancePage.SelectedValueIndex := 0;
  end
  else
  begin
    MaintenancePage.Add('Repair installation (Reinstall files & restore shortcuts — keeps all data)');
    MaintenancePage.Add('Update / Reinstall SpottyPlaylist v{#MyAppVersion}');
    MaintenancePage.Add('Uninstall SpottyPlaylist from this computer');
    MaintenancePage.SelectedValueIndex := 0;
  end;
end;

function IsUninstallSelected(): Boolean;
begin
  Result := ExistingInstallFound and (MaintenancePage <> nil) and (MaintenancePage.SelectedValueIndex = 2);
end;

function ShouldSkipPage(PageID: Integer): Boolean;
begin
  Result := False;
  // For in-place Update or Repair, jump straight from Maintenance selection to Ready/Install.
  if ExistingInstallFound and (MaintenancePage <> nil) and (not IsUninstallSelected()) then
  begin
    if (PageID = wpSelectDir) or (PageID = wpSelectTasks) then
      Result := True;
  end;
end;

procedure CancelButtonClick(CurPageID: Integer; var Cancel, Confirm: Boolean);
begin
  if ClosingForUninstall then
    Confirm := False;
end;

function NextButtonClick(CurPageID: Integer): Boolean;
var
  ErrCode: Integer;
begin
  Result := True;
  if ExistingInstallFound and (MaintenancePage <> nil) and (CurPageID = MaintenancePage.ID) then
  begin
    if IsUninstallSelected() then
    begin
      if (ExistingUninstallExe <> '') and FileExists(ExistingUninstallExe) then
      begin
        if not Exec(ExistingUninstallExe, '', '', SW_SHOW, ewNoWait, ErrCode) then
        begin
          MsgBox('Could not launch uninstaller (error ' + IntToStr(ErrCode) + ').', mbError, MB_OK);
          Result := False;
          Exit;
        end;
        // Close setup silently while the uninstaller runs.
        ClosingForUninstall := True;
        Result := False;
        WizardForm.Close;
      end
      else
      begin
        MsgBox('Uninstaller executable was not found. Use Repair first or uninstall from Windows Apps & Features.', mbError, MB_OK);
        Result := False;
      end;
    end;
  end;
end;

function UpdateReadyMemo(Space, NewLine, MemoUserInfoInfo, MemoDirInfo, MemoTypeInfo,
  MemoComponentsInfo, MemoGroupInfo, MemoTasksInfo: String): String;
var
  ModeLabel: String;
begin
  if ExistingInstallFound and (MaintenancePage <> nil) then
  begin
    if (CompareSemVer(ExistingVersion, '{#MyAppVersion}') < 0) and (MaintenancePage.SelectedValueIndex = 0) then
      ModeLabel := 'Mode:' + NewLine + Space + 'Update (v' + ExistingVersion + ' -> v{#MyAppVersion}) — user data preserved'
    else
      ModeLabel := 'Mode:' + NewLine + Space + 'Repair / Reinstall v{#MyAppVersion} — user data & settings preserved';
    Result := ModeLabel + NewLine + NewLine + MemoDirInfo + NewLine + NewLine +
      'User Data:' + NewLine + Space + ExpandConstant('{#MyAppDataDir}') + ' (kept untouched)';
  end
  else
  begin
    Result := MemoDirInfo;
    if MemoTasksInfo <> '' then
      Result := Result + NewLine + NewLine + MemoTasksInfo;
  end;
end;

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
        'This includes your song history database, Discord/Twitch mappings, and saved credentials.' + #13#10 +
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
