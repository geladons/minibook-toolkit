; Inno Setup script for power-mode — user-scope installer, no administrator
; rights required.
;
; Build contract (validated empirically on the development machine, see
; AGENT_LOG.md round 7):
;   1. cargo build --release must have produced target\release\power-mode.exe
;      (the script references it relative to this file's location).
;   2. Compile with the Inno Setup compiler:
;        & "C:\Program Files\Inno Setup 7\ISCC.exe" scripts\installer.iss
;      (or wherever Inno Setup 6/7 is installed; the script uses no features
;      beyond what Inno 6.3+ provides — ArchitecturesAllowed x64compatible —
;      so any recent Inno version works).
;   3. The compiled installer lands in target\installer\ (gitignored).
;
; Design decisions, deliberately:
;
; * USER-SCOPE install (PrivilegesRequired=lowest): the application itself
;   never needs elevation, so neither does its installer. The default
;   directory is the Windows per-user programs convention
;   (%LOCALAPPDATA%\Programs\power-mode) — the same layout the development
;   machine's manual installation already used.
; * NO autostart task in this installer: the application manages its own
;   HKCU Run entry (self-healing at every startup, user-controllable from
;   its settings, default on). A second writer here would create two
;   sources of truth for one registry value; the installer leaves the
;   mechanism entirely to the application. See src/autostart.rs.
; * The running application cannot be closed gracefully at all: it
;   redefines window close as back-to-tray, so the Restart Manager's
;   message-based close is a no-op — measured empirically: an update
;   install over a running copy fails with exit code 5 without the custom
;   step. Both install (PrepareToInstall) and uninstall therefore
;   force-terminate exactly this installation's processes through the
;   exact-path CIM/WMI filter — crash-safe by the application's own design;
;   see the [Code] section header for the full reasoning. CloseApplications
;   stays enabled as a harmless second line of defense.
; * User configuration (%APPDATA%\power-mode) is never touched silently:
;   the uninstaller ASKS before removing it, because power scheme GUIDs,
;   backup state and hooks live there and the user may reinstall.
; * Persistent power-settings the app may have written while its features
;   were enabled (lid/power button actions and Sleep Guardian RTCWAKE inside
;   power schemes) are application state, not installer state: turning those
;   features off before uninstalling restores the system, and the
;   uninstaller says so. This is documented in README.md.

#define MyAppVersion "0.10.0"
; ^^^ Keep in sync with Cargo.toml `version` and power-mode.rc. The release
; checklist in docs/RELEASING.md includes this line explicitly.

[Setup]
; Stable application identity. NEVER change this GUID once published:
; it is how Windows recognizes upgrades and uninstalls of the same product.
AppId={{2BAE56EB-43FE-4B47-9B42-42F7FD36F0DB}
AppName=power-mode
AppVersion={#MyAppVersion}
AppVerName=power-mode {#MyAppVersion}
AppPublisher=power-mode open source project
; Forward-looking project home; confirmed at first GitHub release (see
; docs/RELEASING.md checklist item).
AppPublisherURL=https://github.com/geladons/power-mode
AppSupportURL=https://github.com/geladons/power-mode/issues
AppUpdatesURL=https://github.com/geladons/power-mode/releases
AppCopyright=MIT License — clean-room implementation
VersionInfoVersion=0.10.0.0
VersionInfoDescription=power-mode {#MyAppVersion} installer

PrivilegesRequired=lowest
; Per-user install root; no Program Files elevation anywhere.
DefaultDirName={localappdata}\Programs\power-mode
DisableDirPage=no
DirExistsWarning=no

; 64-bit binary; x64compatible covers x64 Windows plus ARM64 Windows 11
; emulation (the binary is x86_64 either way).
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible

; Installer artifact naming: target\installer\power-mode-0.10.0-setup.exe
OutputDir=..\target\installer
OutputBaseFilename=power-mode-{#MyAppVersion}-setup
Compression=lzma2/ultra64
SolidCompression=yes

WizardStyle=modern
; The application has no bundlable assets of its own (icons are procedural);
; the default wizard images are used deliberately.

; Gracefully close a running power-mode (install/update/uninstall) through
; the Restart Manager instead of failing with file-in-use.
CloseApplications=yes
CloseApplicationsFilter=power-mode.exe
RestartApplications=no

; Uninstaller presentation and behavior.
UninstallDisplayName=power-mode
UninstallDisplayIcon={app}\power-mode.exe
; A power-mode uninstall should never require a reboot for its own files.
RestartIfNeededByRun=no

; Start menu entry only — a tray utility does not want a desktop icon.
DefaultGroupName=power-mode

; Keep the installer's own metadata honest and reproducible.
SetupMutex=power-mode-setup-mutex
ChangesEnvironment=no
ChangesAssociations=no

[Files]
Source: "..\target\release\power-mode.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\power-mode"; Filename: "{app}\power-mode.exe"
Name: "{group}\Uninstall power-mode"; Filename: "{uninstallexe}"

; The application cannot usefully be launched silently at the very end of
; installation because it is a tray process — but offering to run it is
; exactly what users expect from a tray utility installer.
[Run]
Filename: "{app}\power-mode.exe"; Description: "Launch power-mode now"; Flags: postinstall nowait skipifsilent unchecked

[Code]
// Stop running copies of THIS installation before files are removed.
//
// Why not Restart Manager / WM_CLOSE: power-mode is a tray application whose
// window close is deliberately redefined as "back to tray" (src/app.rs —
// close requests are cancelled and the widget hides), so neither the
// Restart Manager nor CloseMainWindow can ever exit it. Inno's uninstaller
// moreover never invokes the Restart Manager at all (measured on Inno
// 7.1.1: the UninstallCloseApplications directive does not exist). The only
// correct shutdown is process termination, and that is safe here by design:
// every persistent write in power-mode is crash-atomic (backups are merged
// before writes and never overwritten; startup convergence completes
// interrupted sequences), so termination loses nothing.
//
// The filter is the EXACT install path: other copies of the same product
// (a parallel install, a development build) are never touched.
//
// Measured implementation constraint (round 7, AGENT_LOG): the uninstaller
// is a 32-bit process even in x64 install mode, so its PowerShell child is
// SysWOW64 PowerShell — and 32-bit Get-Process CANNOT read the .Path of
// 64-bit processes (empty string, verified empirically), which silently
// breaks any exact-path matching. Get-CimInstance Win32_Process goes
// through the WMI service instead and reports ExecutablePath correctly
// regardless of the client's bitness. The command deliberately contains no
// nested double quotes: the whole -Command payload is wrapped in one pair.
procedure StopInstalledInstances;
var
  ExePath, PsCommand, Params: string;
  ResultCode: Integer;
begin
  ExePath := ExpandConstant('{app}\power-mode.exe');
  PsCommand :=
    'Get-CimInstance Win32_Process | ' +
    'Where-Object { $_.ExecutablePath -eq ''' + ExePath + ''' } | ' +
    'ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }';
  Params :=
    '-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -Command "' +
    PsCommand + '"';
  Exec('powershell.exe', Params, '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  // Process death is asynchronous; give the handles a moment to release.
  Sleep(1200);
end;

function InitializeUninstall: Boolean;
begin
  Result := True;
  // No separate "app is running" prompt: the uninstaller confirmation the
  // user already accepted covers the removal, termination is crash-safe by
  // design, and a second dialog would only train click-through.
  StopInstalledInstances;
end;

// Install/update needs the same termination, and it is NOT optional:
// measured on this machine (round 7, AGENT_LOG.md) an update install over a
// running power-mode FAILS with exit code 5 — Inno's CloseApplications asks
// the Restart Manager to close the app, the Restart Manager uses window
// messages, and power-mode redefines window close as back-to-tray, so the
// close never happens, the exe stays locked and the copy step cannot
// proceed. Terminating exactly this installation's processes before the
// install step is the only working path; it is crash-safe by the
// application's own design (backups merged before writes, never
// overwritten, startup convergence completes interrupted sequences).
// PrepareToInstall runs after the user confirms the install, so cancelling
// the wizard never kills a running copy.
function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  StopInstalledInstances;
end;

// Offer — never force — removal of the user configuration directory.
// The config holds the user's hooks, backup state for crash-safe restore,
// and scheme GUIDs; silently deleting it would destroy data a reinstalling
// user may want, while silently keeping it leaves residue behind a user
// who is deliberately purging. Asking is the only honest default.
//
// Safety contract: in silent uninstalls NOTHING is asked and NOTHING extra
// is deleted. Suppressed MsgBox calls return their default button, which
// would make an unattended uninstall destroy configuration data — that is
// why the entire interactive block is gated on UninstallSilent, and why
// the destructive question additionally defaults to NO (MB_DEFBUTTON2)
// interactively.
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  ConfigDir: string;
begin
  if CurUninstallStep = usPostUninstall then
  begin
    if not UninstallSilent then
    begin
      ConfigDir := ExpandConstant('{userappdata}\power-mode');
      if DirExists(ConfigDir) then
      begin
        if MsgBox('Remove power-mode configuration files too?' #13#10#13#10 +
                  ConfigDir + #13#10#13#10 +
                  'Choose Yes only if you do not plan to reinstall: the configuration ' +
                  'stores your hooks and the crash-recovery backups of your original ' +
                  'Windows power settings.',
                  mbConfirmation, MB_YESNO or $100 { MB_DEFBUTTON2 }) = IDYES then
        begin
          DelTree(ConfigDir, True, True, True);
        end;
      end;
      // One-time informational reminder about persistent power settings the
      // application may have written while its features were active. The
      // application writes nothing until a feature is enabled, and startup
      // convergence restores originals when features are turned off while the
      // app is still installed — so the truly clean uninstall path is to turn
      // the features off first, and the user deserves to know that.
      MsgBox('Note: if you used Agent mode, custom lid actions, a managed power ' +
             'button action or the Sleep/Battery Guardian, those features wrote ' +
             'persistent Windows power settings whose originals were meant to be ' +
             'restored when the feature is turned off inside power-mode (guardian ' +
             'off means both hibernation thresholds set to zero). If you uninstalled ' +
             'with a feature still active, the settings remain ordinary powercfg ' +
             'values — you can change them in Windows power options. Sleep ' +
             'remediation rollback is available after reinstalling when its backup ' +
             'configuration was kept.',
             mbInformation, MB_OK);
    end;
  end;
end;
