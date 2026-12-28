; Inno Setup script for MiniBook Toolkit — user-scope installer, no
; administrator rights required for the application itself.
;
; Build contract:
;   1. cargo build --release must have produced both
;      target\release\minibook-toolkit.exe and
;      target\release\minibook-toolkit-hw.exe.
;   2. Compile with Inno Setup 6.3+/7:
;        & "C:\Program Files\Inno Setup 7\ISCC.exe" scripts\installer.iss
;      (or the per-user Inno installation used on the release machine).
;   3. The compiled installer lands in target\installer\ (gitignored).
;
; Upgrade/AppId decision (round 11, deliberate): the installer KEEPS the
; power-mode AppId. It is the same product and Windows must see one upgrade
; chain rather than two parallel "installed apps". Because the product and
; paths were rebranded, UsePreviousAppDir/UsePreviousGroup are disabled and
; the [Code] section performs an explicit legacy-install cleanup: terminate
; the old exact-path process, install into the rebranded directory, remove
; the old executable/uninstaller/Start Menu entry, and leave any foreign
; user files untouched. A new AppId would have created duplicate uninstall
; registrations and an objectively broken upgrade path.
;
; Other design decisions:
; * USER-SCOPE install (PrivilegesRequired=lowest): ordinary mode switching
;   never needs elevation, so neither does installation. The optional
;   hardware service is not installed by this installer; it is deployed later
;   only from inside the product behind an explicit UAC consent.
; * NO autostart task: the application manages its own HKCU Run entry
;   (self-healing, user-controllable, default on). One registry value must
;   have one owner.
; * The running tray application cannot be closed gracefully: it redefines
;   window close as back-to-tray. Install/update/uninstall therefore
;   terminates exact-path processes before file operations. Every persistent
;   application write is crash-atomic or convergence-recoverable by design.
; * User configuration is never removed silently. Interactive uninstall asks
;   (default No) before deleting either the current or pre-rebrand config
;   tree; silent uninstall never deletes configuration.

#define MyAppVersion "0.17.2"
; ^^^ Keep in sync with Cargo.toml `version` and minibook-toolkit.rc.

[Setup]
; Stable application identity, intentionally unchanged across the rebrand.
; Never change this GUID: it is the single upgrade/uninstall chain.
AppId={{2BAE56EB-43FE-4B47-9B42-42F7FD36F0DB}
AppName=MiniBook Toolkit
AppVersion={#MyAppVersion}
AppVerName=MiniBook Toolkit {#MyAppVersion}
AppPublisher=MiniBook Toolkit open source project
AppPublisherURL=https://github.com/geladons/minibook-toolkit
AppSupportURL=https://github.com/geladons/minibook-toolkit/issues
AppUpdatesURL=https://github.com/geladons/minibook-toolkit/releases
AppCopyright=MIT License — clean-room implementation
VersionInfoVersion=0.11.0.0
VersionInfoDescription=MiniBook Toolkit {#MyAppVersion} installer

PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\minibook-toolkit
DisableDirPage=no
DirExistsWarning=no
; The rebrand deliberately does not inherit the old power-mode directory or
; Start Menu group. Legacy artifacts are cleaned explicitly in [Code] after
; a successful install instead of silently installing the new product into
; the old identity.
UsePreviousAppDir=no
UsePreviousGroup=no

; 64-bit binary; x64compatible covers x64 Windows plus ARM64 Windows 11
; emulation (the binary is x86_64 either way).
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible

OutputDir=..\target\installer
OutputBaseFilename=minibook-toolkit-{#MyAppVersion}-setup
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern

CloseApplications=yes
CloseApplicationsFilter=minibook-toolkit.exe,minibook-toolkit-hw.exe
RestartApplications=no

UninstallDisplayName=MiniBook Toolkit
UninstallDisplayIcon={app}\minibook-toolkit.exe
RestartIfNeededByRun=no
DefaultGroupName=MiniBook Toolkit
SetupMutex=minibook-toolkit-setup-mutex
ChangesEnvironment=no
ChangesAssociations=no

[Files]
Source: "..\target\release\minibook-toolkit.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\release\minibook-toolkit-hw.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\MiniBook Toolkit"; Filename: "{app}\minibook-toolkit.exe"
Name: "{group}\Uninstall MiniBook Toolkit"; Filename: "{uninstallexe}"

[Run]
Filename: "{app}\minibook-toolkit.exe"; Description: "Launch MiniBook Toolkit now"; Flags: postinstall nowait skipifsilent unchecked

[Code]
var
  LegacyAppPath: string;
  LegacyIconGroup: string;

function PsSingleQuoted(Text: string): string;
begin
  StringChangeEx(Text, '''', '''''', True);
  Result := '''' + Text + '''';
end;

function CanonicalDir(Path: string): string;
begin
  Result := RemoveBackslashUnlessRoot(ExpandFileName(Path));
end;

// Terminate processes whose executable path is EXACTLY the supplied path.
// Get-CimInstance rather than Get-Process is load-bearing: the uninstaller
// is a 32-bit process and 32-bit Get-Process cannot read 64-bit process
// paths on Windows. Single quotes in paths are doubled before entering the
// PowerShell literal.
procedure StopProcessAtPath(ExePath: string);
var
  PsCommand, Params: string;
  ResultCode: Integer;
begin
  if ExePath = '' then
    exit;
  PsCommand :=
    'Get-CimInstance Win32_Process | ' +
    'Where-Object { $_.ExecutablePath -eq ' + PsSingleQuoted(ExePath) + ' } | ' +
    'ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }';
  Params :=
    '-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -Command "' +
    PsCommand + '"';
  Exec('powershell.exe', Params, '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
end;

procedure StopInstalledInstances;
var
  CurrentExe, LegacyExe: string;
begin
  CurrentExe := ExpandConstant('{app}\minibook-toolkit.exe');
  StopProcessAtPath(CurrentExe);
  if LegacyAppPath <> '' then
  begin
    LegacyExe := AddBackslash(LegacyAppPath) + 'power-mode.exe';
    StopProcessAtPath(LegacyExe);
  end;
  // Process death is asynchronous; give image handles a moment to release.
  Sleep(1200);
end;

function InitializeSetup: Boolean;
var
  UninstallKey, Value: string;
begin
  Result := True;
  LegacyAppPath := '';
  LegacyIconGroup := '';
  UninstallKey :=
    'Software\Microsoft\Windows\CurrentVersion\Uninstall\' +
    '{2BAE56EB-43FE-4B47-9B42-42F7FD36F0DB}_is1';
  if RegQueryStringValue(HKCU, UninstallKey, 'Inno Setup: App Path', Value) then
  begin
    // The same AppId also sees reinstalls of MiniBook Toolkit itself. Treat
    // the previous location as legacy only when the old executable actually
    // exists there; otherwise upgrade/reinstall cleanup must not touch the
    // current installation.
    if FileExists(AddBackslash(Value) + 'power-mode.exe') then
    begin
      LegacyAppPath := RemoveBackslashUnlessRoot(Value);
      if not RegQueryStringValue(HKCU, UninstallKey, 'Inno Setup: Icon Group', LegacyIconGroup) then
        LegacyIconGroup := 'power-mode';
    end;
  end;
end;

function InitializeUninstall: Boolean;
begin
  Result := True;
  // No separate prompt: the user already confirmed uninstall, termination is
  // crash-safe, and exact-path filtering protects other copies.
  StopInstalledInstances;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  StopInstalledInstances;
end;

procedure RemoveLegacyInstallArtifacts;
var
  NewDir, LegacyDir, IconDir: string;
begin
  if LegacyAppPath = '' then
    exit;

  LegacyDir := AddBackslash(LegacyAppPath);
  NewDir := AddBackslash(ExpandConstant('{app}'));

  // The old executables are product residue in every layout, including the
  // unusual case where the user manually chose the old directory again. The
  // hardware helper is deliberately included: leaving it behind would let a
  // legacy SCM registration resurrect a privileged pre-rebrand broker.
  DeleteFile(LegacyDir + 'power-mode.exe');
  DeleteFile(LegacyDir + 'power-mode-hw.exe');

  // When the directories differ, remove the files the old installer owned.
  // DeleteFile/RemoveDir never recurse here: foreign user files make the
  // directory stay behind rather than being destroyed. Empty directories
  // disappear; non-empty ones are honestly preserved.
  if not SameText(CanonicalDir(LegacyDir), CanonicalDir(NewDir)) then
  begin
    DeleteFile(LegacyDir + 'LICENSE');
    DeleteFile(LegacyDir + 'unins000.exe');
    DeleteFile(LegacyDir + 'unins000.dat');
    DeleteFile(LegacyDir + 'unins000.msg');
    RemoveDir(LegacyAppPath);
  end;

  if LegacyIconGroup = '' then
    LegacyIconGroup := 'power-mode';
  IconDir := ExpandConstant('{userprograms}\' + LegacyIconGroup);
  DeleteFile(AddBackslash(IconDir) + 'power-mode.lnk');
  DeleteFile(AddBackslash(IconDir) + 'Uninstall power-mode.lnk');
  RemoveDir(IconDir);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    RemoveLegacyInstallArtifacts;
end;

function HwServiceRegistered(ServiceName: string): Boolean;
var
  ResultCode: Integer;
begin
  // sc.exe's exit status is service-presence truth and is not localized.
  // If even the query cannot execute, treat the service as present so the
  // privileged runtime image is never deleted out from under a registration.
  if Exec('sc.exe', 'query ' + ServiceName, '', SW_HIDE,
          ewWaitUntilTerminated, ResultCode) then
    Result := ResultCode = 0
  else
    Result := True;
end;

function AnyHardwareServiceStatePresent: Boolean;
begin
  Result :=
    HwServiceRegistered('minibook-toolkit-hw') or
    HwServiceRegistered('power-mode-hw') or
    FileExists(ExpandConstant('{commonappdata}\minibook-toolkit\bin\minibook-toolkit-hw.exe'));
end;

// The service must be offered for removal BEFORE Inno deletes the application
// files: the elevated helper has to be the copy beside the app, not the
// hardened SCM runtime image. A process cannot delete its own executable on
// Windows, while the product helper's --remove path can remove the separate
// runtime image after deleting the service registration. At usUninstall the
// user has already confirmed uninstall, but the payload still exists.
procedure OfferHardwareServiceRemoval;
var
  HelperExe: string;
  ErrorCode: Integer;
begin
  if UninstallSilent then
    exit;
  if not AnyHardwareServiceStatePresent then
    exit;
  HelperExe := ExpandConstant('{app}\minibook-toolkit-hw.exe');
  if not FileExists(HelperExe) then
    exit;
  if MsgBox('Remove the optional MiniBook Toolkit hardware service too?' #13#10#13#10 +
            'This requires one administrator (UAC) consent. If you cancel or ' +
            'decline, the service remains installed and can be removed later ' +
            'by reinstalling MiniBook Toolkit and using Settings → Hardware.',
            mbConfirmation, MB_YESNO or $100 { MB_DEFBUTTON2 }) = IDYES then
  begin
    ShellExec('runas', HelperExe, '--remove', '', SW_HIDE,
              ewWaitUntilTerminated, ErrorCode);
  end;
end;

// Offer — never force — removal of user configuration. Both config trees
// are named because collision survivors of a migration can legitimately
// remain in the legacy tree. Interactive default is NO; silent uninstall
// performs no destructive config cleanup at all.
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  ConfigDir, LegacyConfigDir: string;
begin
  if CurUninstallStep = usUninstall then
  begin
    OfferHardwareServiceRemoval;
  end;

  if CurUninstallStep = usPostUninstall then
  begin
    if not UninstallSilent then
    begin
      ConfigDir := ExpandConstant('{userappdata}\minibook-toolkit');
      LegacyConfigDir := ExpandConstant('{userappdata}\power-mode');
      if DirExists(ConfigDir) or DirExists(LegacyConfigDir) then
      begin
        if MsgBox('Remove MiniBook Toolkit configuration files too?' #13#10#13#10 +
                  ConfigDir + #13#10 +
                  LegacyConfigDir + #13#10#13#10 +
                  'Choose Yes only if you do not plan to reinstall: the configuration ' +
                  'stores your automation rules, hooks, hardware preferences and the ' +
                  'crash-recovery backups of your original Windows power settings. ' +
                  'The legacy power-mode path is included only because migration ' +
                  'collision survivors may remain there.',
                  mbConfirmation, MB_YESNO or $100 { MB_DEFBUTTON2 }) = IDYES then
        begin
          DelTree(ConfigDir, True, True, True);
          DelTree(LegacyConfigDir, True, True, True);
        end;
      end;

      MsgBox('Note: if you used Agent mode, custom lid actions, a managed power ' +
             'button action or the Sleep/Battery Guardian, those features wrote ' +
             'persistent Windows power settings whose originals were meant to be ' +
             'restored when the feature is turned off inside MiniBook Toolkit ' +
             '(guardian off means both hibernation thresholds set to zero). If ' +
             'you uninstalled with a feature still active, the settings remain ' +
             'ordinary powercfg values — you can change them in Windows power ' +
             'options. Sleep remediation rollback is available after reinstalling ' +
             'when its backup configuration was kept.' #13#10#13#10 +
             'A display profile stays installed until removed from ' +
             'Settings > Display.',
             mbInformation, MB_OK);
    end;
  end;
end;
