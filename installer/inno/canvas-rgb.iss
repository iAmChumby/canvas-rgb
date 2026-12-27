; canvas-rgb Windows installer (Inno Setup 6). Built by tools/build-installer.ps1:
;   ISCC.exe /DAppVersion=0.1.0 /DPayloadDir=<dist\payload> /DOutDir=<dist> canvas-rgb.iss
;
; The machine-wide work is NOT done by [Files]/[Registry] here. It is the existing, tested PowerShell
; (installer\setup-elevated.ps1 -InnoMode, uninstall-elevated.ps1 -InnoMode); this file collects the
; choices, runs the scripts in a fixed order, and lets Inno own the files, the Start menu shortcut and the
; one Installed apps entry (canvas-rgb_is1).

#ifndef AppVersion
  #define AppVersion "0.26.0"
#endif
; VersionInfoVersion must be numeric x.x.x.x: a test build such as 0.2.1-dev.12 keeps its full string in
; AppVersion and uses only the part before the "-" here.
#define PreIdx Pos("-", AppVersion)
#if PreIdx > 0
  #define NumericVersion Copy(AppVersion, 1, PreIdx - 1)
#else
  #define NumericVersion AppVersion
#endif
#ifndef PayloadDir
  #define PayloadDir "..\..\dist\payload"
#endif
#define PawnIoUrl "https://github.com/namazso/PawnIO"

#ifndef OutDir
  #define OutDir "..\..\dist"
#endif

[Setup]
; Same AppId as the script install's registry key name. Inno always appends _is1 to the key, so the script
; install's key (...\Uninstall\canvas-rgb) cannot be adopted; setup-elevated.ps1 -InnoMode removes it.
AppId=canvas-rgb
AppName=canvas-rgb
AppVersion={#AppVersion}
AppVerName=canvas-rgb {#AppVersion}
AppPublisher=Luke Edwards
AppPublisherURL=https://github.com/iAmChumby/canvas-rgb
AppSupportURL=https://github.com/iAmChumby/canvas-rgb/issues
AppUpdatesURL=https://github.com/iAmChumby/canvas-rgb/releases
AppCopyright=Copyright 2026 Luke Edwards
VersionInfoVersion={#NumericVersion}
DefaultDirName={code:GetDefaultDir}
UsePreviousAppDir=yes
DisableProgramGroupPage=yes
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
; A failed run's log is kept and can go in a report (#1099).
SetupLogging=yes
LicenseFile=..\..\LICENSE
SetupIconFile=..\..\app\src-tauri\icons\icon.ico
UninstallDisplayIcon={app}\canvas-rgb.exe
OutputDir={#OutDir}
#ifdef TestFailures
OutputBaseFilename=canvas-rgb-setup-{#AppVersion}-test-failures
#else
OutputBaseFilename=canvas-rgb-setup-{#AppVersion}
#endif
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
; setup-elevated.ps1 stops the service, daemon and tray itself; Restart Manager must not touch them.
CloseApplications=no
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Dirs]
; check-install-dir.ps1 makes {app} before Inno copies a file, so Inno takes it for a folder that was already
; there and would leave it behind, empty (#1142). An uninstall removes it only when nothing is in it.
Name: "{app}"; Flags: uninsalwaysuninstall

[Files]
; Prebuilt binaries (target\release, staged by build-installer.ps1) and the installer scripts.
Source: "{#PayloadDir}\canvas-rgbd.exe";    DestDir: "{app}"; Flags: ignoreversion
#ifdef TestFailures
; /FAIL=copy: a real copy error right after the first file. The source is never there.
Source: "{tmp}\canvas-rgb-missing-on-purpose"; DestDir: "{app}"; Flags: external; Check: FailAt('copy')
#endif
Source: "{#PayloadDir}\canvas-rgb.exe";     DestDir: "{app}"; Flags: ignoreversion
Source: "{#PayloadDir}\canvas-rgb-svc.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#PayloadDir}\canvas-rgb-cli.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#PayloadDir}\LICENSE";            DestDir: "{app}"; Flags: ignoreversion
Source: "{#PayloadDir}\NOTICE";             DestDir: "{app}"; Flags: ignoreversion
Source: "{#PayloadDir}\installer\*";        DestDir: "{app}\installer"; Flags: ignoreversion
; The skills for AI agents (#1135). The uninstaller removes them with the other files.
Source: "{#PayloadDir}\skills\*";           DestDir: "{app}\skills"; Flags: ignoreversion recursesubdirs createallsubdirs
; Extracted to {tmp} before anything is copied: the pre-install checks (preflight, fetch OpenRGB, stop a running install).
Source: "{#PayloadDir}\installer\lib.ps1";            DestDir: "{tmp}"; Flags: dontcopy
Source: "{#PayloadDir}\installer\preflight.ps1";      DestDir: "{tmp}"; Flags: dontcopy
Source: "{#PayloadDir}\installer\detect.ps1";         DestDir: "{tmp}"; Flags: dontcopy
Source: "{#PayloadDir}\installer\stop-canvas.ps1";    DestDir: "{tmp}"; Flags: dontcopy
Source: "{#PayloadDir}\installer\fetch-openrgb.ps1";  DestDir: "{tmp}"; Flags: dontcopy
Source: "{#PayloadDir}\installer\install-vcredist.ps1"; DestDir: "{tmp}"; Flags: dontcopy
Source: "{#PayloadDir}\installer\setup-report.ps1";   DestDir: "{tmp}"; Flags: dontcopy
Source: "{#PayloadDir}\installer\log-reason.ps1";     DestDir: "{tmp}"; Flags: dontcopy
Source: "{#PayloadDir}\installer\check-install-dir.ps1"; DestDir: "{tmp}"; Flags: dontcopy
Source: "{#PayloadDir}\installer\restart-canvas.ps1"; DestDir: "{tmp}"; Flags: dontcopy
Source: "{#PayloadDir}\installer\openrgb.lock.json";  DestDir: "{tmp}"; Flags: dontcopy

[Icons]
; Same path the script install used (CommonPrograms\canvas-rgb.lnk), so an upgrade replaces it.
Name: "{autoprograms}\canvas-rgb"; Filename: "{app}\canvas-rgb.exe"; Comment: "Lighting, fans and peripherals"

[InstallDelete]
; An update takes away a skill file it no longer ships. Only our own folders: skills\ may hold others.
Type: filesandordirs; Name: "{app}\skills\canvas-rgb-*"

[UninstallDelete]
; Made by setup-elevated.ps1 (not by [Files]), so Inno does not know them.
; The OpenRGB tree is NOT here: uninstall-elevated.ps1 deletes it, because it is the only place
; that knows whether an OpenRGB in it is still running. A folder that holds a running OpenRGB is
; kept whole, never deleted half way (#60).
Type: filesandordirs; Name: "{app}\bin"
Type: filesandordirs; Name: "{app}\uninstall"
; Written by a /UPDATE run (see DeinitializeSetup).
Type: files; Name: "{app}\update-result.json"
Type: files; Name: "{app}\update-running.lock"

[Messages]
; Shown by Inno AFTER InitializeUninstall has already stopped canvas-rgb and handed the fans back.
ConfirmUninstall=canvas-rgb has stopped running and the fans it controlled are back on your motherboard's own settings.%n%nRemove %1 and all of its files?

[Run]
; Everything else runs from [Code] in a fixed order. This is the only [Run] entry.
; The wizard's ticked "Launch canvas-rgb" starts the tray with --onboard, so the window opens on the
; onboarding. skipifsilent: a silent run starts the tray from [Code] instead (CurStepChanged), so the
; two paths never start it twice. There a /SILENT run starts --onboard, a /UPDATE run --after-update,
; and a plain /VERYSILENT run starts nothing (#552).
Filename: "{app}\canvas-rgb.exe"; Parameters: "--onboard"; Description: "Launch canvas-rgb"; Flags: nowait postinstall skipifsilent runasoriginaluser; Check: ScriptsOk

[Code]
const
  UninstallSubkey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\canvas-rgb';
  // PowerShell that exits 0 when %APP% is under %PF% (case-insensitive, whole path segments), else 1. Single
  // quotes are doubled for Pascal; the install-folder tests run this very text for both branches.
  UnderProgramFilesScript = '$a = ([IO.DirectoryInfo]''%APP%'').FullName.TrimEnd(''\'') + ''\''; $b = ([IO.DirectoryInfo]''%PF%'').FullName.TrimEnd(''\'') + ''\''; if ($a.StartsWith($b, [StringComparison]::OrdinalIgnoreCase)) { exit(0) } else { exit(1) }';
  // PowerShell run BEFORE anything in {app} when the protected check copy is missing: it checks {app}, its
  // installer folder, the two scripts the uninstaller runs and the program, with code that does not come from
  // {app}. Exits 1 on a junction, an owner other than SYSTEM or Administrators, a NULL permission list, or a
  // write right given to anyone else. The install-folder tests run this very text on throwaway folders.
  AppCheckScript = '$k = ''S-1-5-18'',''S-1-5-32-544''; $t = ''S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464''; $w = 0x4 -bor 0x2 -bor 0x10 -bor 0x40 -bor 0x100 -bor 0x10000 -bor 0x40000 -bor 0x80000 -bor 0x40000000 -bor 0x10000000; $r = ([IO.DirectoryInfo]''%APP%'').FullName.TrimEnd(''\''); $bad = 0; foreach ($f in $r, ($r + ''\installer''), ($r + ''\installer\uninstall-elev'' + ''ated.ps1''), ($r + ''\installer\lib.ps1''), ($r + ''\installer\uninstall-user.ps1''), ($r + ''\canvas-rgb-svc.exe'')) { if (-not ([IO.File]::Exists($f) -or [IO.Directory]::Exists($f))) { continue }; if ([IO.File]::GetAttributes($f) -band 0x400) { $bad = 1 }; $a = Get-Acl -LiteralPath $f; if ($a.GetSecurityDescriptorSddlForm(''Access'') -eq '''') { $bad = 1 }; if ($k -notcontains $a.GetOwner([Security.Principal.SecurityIdentifier]).Value) { $bad = 1 }; foreach ($x in $a.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier])) { if ($x.AccessControlType -eq ''Allow'' -and -not ($x.PropagationFlags -band 2) -and (([int]$x.FileSystemRights -band $w) -ne 0) -and ($k + $t) -notcontains $x.IdentityReference.Value) { $bad = 1 } } }; exit($bad)';
  // PowerShell run BEFORE the protected check copy runs: it checks that copy's folder, the folder above it and
  // both files the check runs (check-install-dir.ps1 and the lib.ps1 it dot-sources): each must be there, none a
  // junction or symlink, owned by SYSTEM or Administrators, and writable by nobody else. Code that does not come
  // from there, like AppCheckScript. The install-folder tests run this very text on throwaway folders.
  ProtectedCheckScript = '$k = ''S-1-5-18'',''S-1-5-32-544''; $t = ''S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464''; $w = 0x4 -bor 0x2 -bor 0x10 -bor 0x40 -bor 0x100 -bor 0x10000 -bor 0x40000 -bor 0x80000 -bor 0x40000000 -bor 0x10000000; $r = ([IO.DirectoryInfo]''%CHECK%'').FullName.TrimEnd(''\''); $p = ([IO.DirectoryInfo]$r).Parent.FullName; $bad = 0; foreach ($f in $p, $r, ($r + ''\check-install-dir.ps1''), ($r + ''\lib.ps1'')) { if (-not ([IO.File]::Exists($f) -or [IO.Directory]::Exists($f))) { $bad = 1; continue }; if ([IO.File]::GetAttributes($f) -band 0x400) { $bad = 1 }; $a = Get-Acl -LiteralPath $f; if ($a.GetSecurityDescriptorSddlForm(''Access'') -eq '''') { $bad = 1 }; if ($k -notcontains $a.GetOwner([Security.Principal.SecurityIdentifier]).Value) { $bad = 1 }; foreach ($x in $a.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier])) { if ($x.AccessControlType -eq ''Allow'' -and -not ($x.PropagationFlags -band 2) -and (([int]$x.FileSystemRights -band $w) -ne 0) -and ($k + $t) -notcontains $x.IdentityReference.Value) { $bad = 1 } } }; exit($bad)';

var
  SignalRgbPage: TInputOptionWizardPage;
  PawnChoicePage: TInputOptionWizardPage;
  PawnFilePage: TInputFileWizardPage;
  DetPawnIo, DetPawnMissing, DetSgInstalled, DetSgAuto, DetSgRunning, DetSgLeft: String;
  FScriptsOk: Boolean;
  FOpenRgbZip: AnsiString;
  FFailCode: Integer;       // 0 = ok; else the exit code Setup returns (GetCustomSetupExitCode)
  FFailText: String;
  FRestartNeeded: Boolean;  // the Visual C++ runtime asked for a restart (#1098)
  FPrepError: String;       // why PrepareToInstall stopped Setup, for the /UPDATE result file
  FMadeInstallDir: Boolean; // {app} was not there before the install-folder check made it (#1099)
  FPurge: String;           // ' -PurgeConfig' or empty
  FStoppedRunningService: Boolean;  // the first step stopped a running service (#60)
  FStopStepRan: Boolean;            // this run ran stop-canvas.ps1, so a restart-failed marker is its own (#77)
  FElevatedStepRan: Boolean;       // the elevated step was launched: it starts the service itself when it fails (#65)
  FRunningLock: TFileStream;        // held while a /UPDATE run copies and configures (#950)
  FCopyStarted: Boolean;           // Inno's copy of the files started: the folder holds a mix of old and new (#65)
  FInstallDirOk: Boolean;           // the uninstall check passed: the folder only administrators can change (#46)

function ScriptsOk: Boolean;
begin
  Result := FScriptsOk;
end;

function GetParam(const Name, Default: String): String;
var
  I: Integer;
  S, Prefix: String;
begin
  Result := Default;
  Prefix := '/' + Uppercase(Name) + '=';
  for I := 1 to ParamCount do
  begin
    S := ParamStr(I);
    if Pos(Prefix, Uppercase(S)) = 1 then
    begin
      Result := Copy(S, Length(Prefix) + 1, MaxInt);
      Exit;
    end;
  end;
end;

#ifdef TestFailures
// Only in a test build (tools\build-installer.ps1 -TestFailures, #1100): /FAIL=prepare|copy|elevated|user
// makes Setup fail at that point, so its failure paths can be run. A released Setup has none of this.
function FailAt(const Point: String): Boolean;
begin
  Result := Lowercase(GetParam('FAIL', '')) = Point;
end;
#endif

// True for /VERYSILENT. Inno has WizardSilent for both /SILENT and /VERYSILENT, and no separate test.
function IsVerySilent: Boolean;
var
  I: Integer;
begin
  Result := False;
  for I := 1 to ParamCount do
    if Uppercase(ParamStr(I)) = '/VERYSILENT' then Result := True;
end;

// True for /UPDATE, the switch the tray passes when it runs this setup to update itself.
function IsUpdateRun: Boolean;
var
  I: Integer;
begin
  Result := False;
  for I := 1 to ParamCount do
    if Uppercase(ParamStr(I)) = '/UPDATE' then Result := True;
end;

// True for /SERVICEUPDATE, the switch the canvas-rgb service passes when it runs this setup itself (#43).
// Setup then runs as SYSTEM, so "the original user" is SYSTEM, not the person at the keyboard: the per-user
// script and the tray relaunch are skipped here, and the service does both as the console user once
// setup ends (setup-user.ps1, then canvas-rgb.exe --after-update).
function IsServiceUpdateRun: Boolean;
var
  I: Integer;
begin
  Result := False;
  for I := 1 to ParamCount do
    if Uppercase(ParamStr(I)) = '/SERVICEUPDATE' then Result := True;
end;

// Which runs start the tray after the elevated and per-user steps (CurStepChanged), and how:
// a /SERVICEUPDATE never starts it here (the service does, as the console user); any silent /UPDATE
// relaunches it with --after-update; a plain /SILENT starts it on the onboarding; a plain /VERYSILENT
// starts nothing, because that is the mode that asks for no window at all (#552).
// The rule is plain booleans on purpose: installer/tests/Payload.Tests.ps1 reads this very
// expression and evaluates every combination of the four inputs.
function ShouldLaunchTrayOnFinish(SilentRun, VerySilent, UpdateRun, ServiceUpdateRun: Boolean): Boolean;
begin
  Result := SilentRun and (not ServiceUpdateRun) and (UpdateRun or (not VerySilent));
end;

function PsExe: String;
begin
  Result := ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe');
end;

// True when {app} is inside Program Files ({commonpf}). Used only when the protected check copy is missing.
function AppIsUnderProgramFiles: Boolean;
var
  Code: Integer;
  App, Pf, Script: String;
begin
  App := ExpandConstant('{app}');
  Pf := ExpandConstant('{commonpf}');
  StringChangeEx(App, '''', '''''', True);
  StringChangeEx(Pf, '''', '''''', True);
  Script := UnderProgramFilesScript;
  StringChangeEx(Script, '%APP%', App, True);
  StringChangeEx(Script, '%PF%', Pf, True);
  // token: Exec runs as Setup's own administrator token; the script only compares two paths.
  Result := Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'), '-NoProfile -Command "' + Script + '"',
    ExpandConstant('{sys}'), SW_HIDE, ewWaitUntilTerminated, Code) and (Code = 0);
end;

// Runs AppCheckScript on {app}: True when it found nothing wrong. Code is its exit code.
function AppFolderPassesCheck(var Code: Integer): Boolean;
var
  App, Script: String;
begin
  App := ExpandConstant('{app}');
  StringChangeEx(App, '''', '''''', True);
  Script := AppCheckScript;
  StringChangeEx(Script, '%APP%', App, True);
  // token: Exec runs as Setup's own administrator token; the script only reads owners and permissions.
  Result := Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'), '-NoProfile -Command "' + Script + '"',
    ExpandConstant('{sys}'), SW_HIDE, ewWaitUntilTerminated, Code) and (Code = 0);
end;

// Runs ProtectedCheckScript on the protected check copy: True when the copy, its folder and the folder above it
// are all there, junction-free, owned by SYSTEM or Administrators and writable by nobody else. Code is its exit code.
function ProtectedCheckCopyPasses(var Code: Integer): Boolean;
var
  Check, Script: String;
begin
  Check := ExpandConstant('{commonappdata}\canvas-rgb\check');
  StringChangeEx(Check, '''', '''''', True);
  Script := ProtectedCheckScript;
  StringChangeEx(Script, '%CHECK%', Check, True);
  // token: Exec runs as Setup's own administrator token; the script only reads owners and permissions.
  Result := Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'), '-NoProfile -Command "' + Script + '"',
    ExpandConstant('{sys}'), SW_HIDE, ewWaitUntilTerminated, Code) and (Code = 0);
end;

function RunPs(const ScriptPath, Args: String; AsOriginalUser: Boolean; var Code: Integer): Boolean;
var
  Params: String;
begin
  Params := '-NoProfile -ExecutionPolicy Bypass -File "' + ScriptPath + '" ' + Args;
  // token: ExecAsOriginalUser runs as the person who started Setup (non-elevated); Exec runs as Setup's own
  // administrator token.
  if AsOriginalUser then
    Result := ExecAsOriginalUser(PsExe, Params, ExpandConstant('{sys}'), SW_HIDE, ewWaitUntilTerminated, Code)
  else
    Result := Exec(PsExe, Params, ExpandConstant('{sys}'), SW_HIDE, ewWaitUntilTerminated, Code);
end;

// Starts canvas-rgb again when an install did not finish and this run stopped it (#65): the
// first step stopped the service before it copied anything, and nothing has started it again, so
// the fans would stay on the motherboard's own settings.
// The script decides (it knows what this run did), it writes what it did to a log, and its exit
// code says what happened: 0 the service runs again, 1 it could not be started, 2 it was left
// stopped on purpose (a half-copied folder), 3 there was nothing to start, 4 left stopped but
// Windows may still start it.
// A service update asks too: its service was running, and its start finishes the update (#950).
function RestartCanvasRgb: Integer;
var
  Code: Integer;
  Script, Args: String;
begin
  // This run stopped no running service and copied nothing (a wizard Cancel, or a service the user
  // had stopped): there is nothing to start and nothing to say. This comes before the script is looked for, because
  // the script is extracted only in PrepareToInstall and a Setup that ends earlier does not have
  // it; a missing script must not be read as "could not start" when nothing was stopped (#65).
  Result := 3;
  if not (FStoppedRunningService or IsServiceUpdateRun or FCopyStarted) then Exit;
  // A service was stopped but there is no script to start it: the caller says canvas-rgb is
  // stopped, which is then true.
  Result := 1;
  Script := ExpandConstant('{tmp}\restart-canvas.ps1');
  if FileExists(Script) then
  begin
    Args := '';
    if FStoppedRunningService then Args := Args + ' -StoppedRunningService';
    if FElevatedStepRan then Args := Args + ' -ElevatedStepRan';
    if FCopyStarted then Args := Args + ' -CopyStarted';
    if IsServiceUpdateRun then Args := Args + ' -ServiceUpdate';
    Args := Args + ' -LogFile "' + ExpandConstant('{tmp}\canvas-rgb-restart.log') + '"';
    // token: Exec runs as Setup's own administrator token; the script only starts the service.
    if Exec(PsExe, '-NoProfile -ExecutionPolicy Bypass -File "' + Script + '"' + Args,
        ExpandConstant('{sys}'), SW_HIDE, ewWaitUntilTerminated, Code) then
      Result := Code;
  end;
  // "Could not be started" is only said by a run that took something down (#950).
  if (Result = 1) and not (FStoppedRunningService or FCopyStarted) then Result := 3;
end;

function LogTail(const LogPath: String): String;
var
  Text: AnsiString;
begin
  Result := '';
  if LoadStringFromFile(LogPath, Text) then
  begin
    { The log is UTF-8 (the PowerShell scripts write it as UTF-8 without a BOM). Decoded as UTF-8,
      so the message the person reads is the text that was written: read as the system code page
      a BOM showed up as three odd characters, and every accent was wrong (#60). }
    Result := Utf8Decode(Text);
    if (Length(Result) > 0) and (Result[1] = #65279) then
      Result := Copy(Result, 2, MaxInt);
    if Length(Result) > 1200 then Result := '...' + Copy(Result, Length(Result) - 1199, 1200);
  end;
end;

// Why a script failed, short enough for the page and the box: log-reason.ps1 picks the lines.
// lib.ps1 is already in {tmp}; PrepareToInstall put it there.
function LogReason(const LogPath: String): String;
var
  Code: Integer;
  OutPath: String;
  Text: AnsiString;
begin
  Result := 'The log is kept in ' + '%ProgramData%\canvas-rgb\logs\setup' + '.';
  OutPath := ExpandConstant('{tmp}\canvas-rgb-reason.txt');
  DeleteFile(OutPath);
  ExtractTemporaryFile('log-reason.ps1');
  if RunPs(ExpandConstant('{tmp}\log-reason.ps1'), '-LogFile "' + LogPath + '" -OutFile "' + OutPath + '"', False, Code) and (Code = 0) and LoadStringFromFile(OutPath, Text) then
    Result := Utf8Decode(Text);
end;

// An existing script install lives where its InstallLocation says. Inno installs are found by UsePreviousAppDir.
function GetDefaultDir(Param: String): String;
var
  Loc: String;
begin
  Result := ExpandConstant('{autopf}\canvas-rgb');
  if RegQueryStringValue(HKLM64, UninstallSubkey, 'InstallLocation', Loc) and (Loc <> '') then
    Result := Loc;
end;

// ---- what is already on this PC (detect.ps1, read-only) ----

procedure ReadDetection;
var
  Lines: TArrayOfString;
  I, P, Code: Integer;
  OutPath, Line: String;
  Ran: Boolean;
begin
  DetPawnIo := 'Unknown';
  DetPawnMissing := '';
  DetSgInstalled := 'Unknown';
  DetSgAuto := '0';
  DetSgRunning := '0';
  DetSgLeft := '';
  ExtractTemporaryFile('lib.ps1');
  ExtractTemporaryFile('detect.ps1');
  OutPath := ExpandConstant('{tmp}\detect.txt');
  Ran := False;
  try
    // As the logged-in user first: SignalRGB's start-up entries belong to that account.
    Ran := RunPs(ExpandConstant('{tmp}\detect.ps1'), '-OutFile "' + OutPath + '"', True, Code) and FileExists(OutPath);
  except
    Ran := False;
  end;
  if not Ran then Ran := RunPs(ExpandConstant('{tmp}\detect.ps1'), '-OutFile "' + OutPath + '"', False, Code) and FileExists(OutPath);
  if (not Ran) or (not LoadStringsFromFile(OutPath, Lines)) then Exit;
  for I := 0 to GetArrayLength(Lines) - 1 do
  begin
    Line := Lines[I];
    P := Pos('=', Line);
    if P = 0 then Continue;
    if Copy(Line, 1, P - 1) = 'pawnio' then DetPawnIo := Copy(Line, P + 1, MaxInt);
    if Copy(Line, 1, P - 1) = 'pawnio_missing' then DetPawnMissing := Copy(Line, P + 1, MaxInt);
    if Copy(Line, 1, P - 1) = 'signalrgb_installed' then
    begin
      DetSgInstalled := Copy(Line, P + 1, MaxInt);
      if DetSgInstalled = '1' then DetSgInstalled := 'Yes'
      else if DetSgInstalled = '0' then DetSgInstalled := 'No';
    end;
    if Copy(Line, 1, P - 1) = 'signalrgb_autostarts' then DetSgAuto := Copy(Line, P + 1, MaxInt);
    if Copy(Line, 1, P - 1) = 'signalrgb_running' then DetSgRunning := Copy(Line, P + 1, MaxInt);
    if Copy(Line, 1, P - 1) = 'signalrgb_left' then DetSgLeft := Copy(Line, P + 1, MaxInt);
  end;
end;

function PawnIoIsReady: Boolean;
begin
  Result := (DetPawnIo = 'Ready') or (DetPawnIo = 'NeedsModules');
end;

// The silent switches win; in a silent run nothing is taken from the pages (they never showed) and
// nothing about SignalRGB changes unless /SIGNALRGB=Y is given.
function GetSignalRgb: String;
begin
  Result := 'N';
  if Uppercase(GetParam('SIGNALRGB', 'N')) = 'Y' then Result := 'Y'
  else if (not WizardSilent) and (SignalRgbPage <> nil) and (DetSgInstalled <> 'No') and SignalRgbPage.Values[0] then Result := 'Y';
end;

function GetPawnIoPath: String;
begin
  Result := GetParam('PAWNIO', '');
  if (Result = '') and (not WizardSilent) and (not PawnIoIsReady) and (PawnChoicePage <> nil) and (PawnFilePage <> nil) then
    if PawnChoicePage.Values[1] then Result := Trim(PawnFilePage.Values[0]);
end;

procedure OpenPawnIoPageClick(Sender: TObject);
var
  Code: Integer;
begin
  // Opened as the logged-in user (not with Setup's administrator rights).
  // token: the original user's, non-elevated.
  ExecAsOriginalUser(ExpandConstant('{win}\explorer.exe'), '{#PawnIoUrl}', '', SW_SHOWNORMAL, ewNoWait, Code);
end;

// Setup raises itself: started normally, it shows the permission prompt, starts a second copy of itself with
// /SPAWNWND= on its command line (Inno Setup 6.7.1, RespawnSetupElevated in Setup.MainFunc.pas) and keeps the
// first, unraised one for ExecAsOriginalUser. A person who starts it "as administrator" leaves no such copy:
// the per-account step then runs under the administrator's account, which on a standard account is somebody
// else's, and "Launch canvas-rgb" starts the tray raised, which it refuses (#1166).
// Sid is a pointer held in four bytes: right only while Setup is a 32-bit program (SetupArchitecture x86, the
// default this script keeps). A 64-bit Setup would need NativeUInt here.
type
  TTokenUser = record
    Sid: Cardinal;
    Attributes: DWORD;
    Bytes: array[0..31] of DWORD;  // room for the SID itself, which Windows puts after the two fields
  end;

function OpenProcessToken(Process: THandle; Access: DWORD; var Token: THandle): BOOL; external 'OpenProcessToken@advapi32.dll stdcall';
function GetCurrentProcess: THandle; external 'GetCurrentProcess@kernel32.dll stdcall';
function CloseHandle(Handle: THandle): BOOL; external 'CloseHandle@kernel32.dll stdcall';
function GetTokenNumber(Token: THandle; InfoClass: Integer; var Info: DWORD; Size: DWORD; var Needed: DWORD): BOOL; external 'GetTokenInformation@advapi32.dll stdcall';
function GetTokenUserInfo(Token: THandle; InfoClass: Integer; var Info: TTokenUser; Size: DWORD; var Needed: DWORD): BOOL; external 'GetTokenInformation@advapi32.dll stdcall';
function IsWellKnownSid(Sid: Cardinal; SidType: Integer): BOOL; external 'IsWellKnownSid@advapi32.dll stdcall';

// The rule of canvas_proto::elevation::must_refuse (#949), for a run by hand. Kind is TokenElevationType:
// 2 is the raised half of a split token. 1 has no other half: a standard user, UAC off and the built-in
// Administrator, who must all still be able to install. Plain booleans and numbers on purpose:
// installer/tests/Payload.Tests.ps1 reads this expression and evaluates it.
function RefuseRaisedStart(SilentRun, UpdateRun, ServiceUpdateRun, RaisedBySetup: Boolean; Kind: Integer; Elevated, UacOn, BuiltInAdmin, IsSystem: Boolean): Boolean;
begin
  Result := (not SilentRun) and (not UpdateRun) and (not ServiceUpdateRun) and (not RaisedBySetup)
    and ((Kind = 2) or ((Kind = 1) and Elevated and (IsSystem or (UacOn and (not BuiltInAdmin)))));
end;

// The whole command line, not ParamStr: Inno leaves its own switches, /SPAWNWND= among them, out of what
// ParamStr gives the script (Setup.MainFunc.pas, ParamIsAutomaticInternal).
function IsRaisedBySetup: Boolean;
begin
  Result := Pos(' /SPAWNWND=', ' ' + Uppercase(GetCmdTail)) > 0;
end;

// Reads the token and asks RefuseRaisedStart. A read that fails says no: Setup never refuses on a guess.
function StartedAsAdministrator: Boolean;
var
  Token: THandle;
  Kind, Elevated, Needed, Lua: DWORD;
  User: TTokenUser;
  Ok: Boolean;
begin
  Result := False;
  if not OpenProcessToken(GetCurrentProcess, 8 {TOKEN_QUERY}, Token) then Exit;
  Ok := GetTokenNumber(Token, 18 {TokenElevationType}, Kind, 4, Needed)
    and GetTokenNumber(Token, 20 {TokenElevation}, Elevated, 4, Needed)
    and GetTokenUserInfo(Token, 1 {TokenUser}, User, 136, Needed);
  if Ok and RegQueryDWordValue(HKLM, 'SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System', 'EnableLUA', Lua) then
    Result := RefuseRaisedStart(WizardSilent, IsUpdateRun, IsServiceUpdateRun, IsRaisedBySetup, Kind, Elevated <> 0, Lua <> 0,
      IsWellKnownSid(User.Sid, 38 {WinAccountAdministratorSid}), IsWellKnownSid(User.Sid, 22 {WinLocalSystemSid}));
  CloseHandle(Token);
end;

// Windows 11 starts at build 22000 (#1097). A run by hand is refused here, before the wizard. An update
// shows no box: preflight.ps1 refuses it and its words reach the tray through update-result.json.
function InitializeSetup: Boolean;
var
  Version: TWindowsVersion;
begin
  Result := True;
  GetWindowsVersionEx(Version);
  if (Version.Build < 22000) and (not IsUpdateRun) and (not IsServiceUpdateRun) then
  begin
    SuppressibleMsgBox('canvas-rgb needs Windows 11. This PC runs an older version of Windows, so nothing was installed or changed.', mbError, MB_OK, IDOK);
    Result := False;
  end
  else if StartedAsAdministrator then
  begin
    SuppressibleMsgBox('Setup was started as an administrator. Close this and double-click the file instead. Setup asks for permission itself. Nothing was installed or changed.', mbError, MB_OK, IDOK);
    Result := False;
  end;
end;

procedure InitializeWizard;
var
  Intro, SgLabel: String;
  Btn: TNewButton;
begin
  ReadDetection;

  // SignalRGB: skipped when it is not installed.
  Intro := 'Both programs control the same lights, so if both run at once they fight over the colors. ' +
    'canvas-rgb can stop SignalRGB from starting with Windows. Nothing is uninstalled, and uninstalling canvas-rgb ' +
    'puts SignalRGB''s start-up setting back the way it was.';
  if DetSgInstalled = 'Unknown' then
    Intro := 'We could not check whether SignalRGB is installed on this PC. ' + Intro
  else if DetSgAuto = '1' then
    Intro := Intro + #13#10 + #13#10 + 'SignalRGB is set to start with Windows right now.'
  else if DetSgLeft = '' then
    Intro := Intro + #13#10 + #13#10 + 'SignalRGB is already set not to start with Windows, so there is nothing to switch off.';
  if DetSgLeft <> '' then
    Intro := Intro + #13#10 + #13#10 + 'Your Startup folder also holds ' + DetSgLeft + '. Setup leaves that alone: delete it yourself if it starts SignalRGB.';
  SgLabel := 'Stop SignalRGB from starting with Windows';
  if DetSgRunning = '1' then
  begin
    Intro := Intro + #13#10 + #13#10 + 'SignalRGB is running right now. If you tick the box, setup closes it. If you leave it unticked, it keeps running.';
    SgLabel := SgLabel + ' and close it now';
  end;
  SignalRgbPage := CreateInputOptionPage(wpSelectDir, 'SignalRGB is installed on this PC',
    'Choose what happens to SignalRGB', Intro, False, False);
  SignalRgbPage.Add(SgLabel);
  SignalRgbPage.Values[0] := (DetSgAuto = '1') and (DetSgInstalled = 'Yes');

  // Fan control: no question when PawnIO is already there.
  Intro := 'canvas-rgb can control the fans in your case. To do that it needs a small free driver called PawnIO';
  if DetPawnIo = 'Unknown' then
    Intro := Intro + '. We could not check whether it is installed on this PC.'
  else
    Intro := Intro + ', which is not installed on this PC yet.';
  Intro := Intro + ' Without it, lighting and everything else still work, and your fan speeds stay on your motherboard''s ' +
    'own settings. You can add PawnIO later by running this setup again.';
  PawnChoicePage := CreateInputOptionPage(SignalRgbPage.ID, 'Fan control', 'Do you want canvas-rgb to control your fans?',
    Intro, True, False);
  PawnChoicePage.Add('Skip fan control for now');
  PawnChoicePage.Add('Set up fan control now, using the PawnIO installer I have downloaded');
  PawnChoicePage.Values[0] := True;
  PawnChoicePage.CheckListBox.Height := ScaleY(60);
  Btn := TNewButton.Create(PawnChoicePage);
  Btn.Parent := PawnChoicePage.Surface;
  Btn.Caption := 'Open the PawnIO download page';
  Btn.Left := 0;
  Btn.Top := PawnChoicePage.CheckListBox.Top + PawnChoicePage.CheckListBox.Height + ScaleY(12);
  Btn.Width := ScaleX(200);
  Btn.Height := ScaleY(26);
  Btn.OnClick := @OpenPawnIoPageClick;

  PawnFilePage := CreateInputFilePage(PawnChoicePage.ID, 'Choose the PawnIO installer',
    'Pick the file you downloaded',
    'Choose the PawnIO installer you downloaded (the file ends in .exe). Setup checks that it is genuinely signed ' +
    'before it runs it, and refuses it if it is not.');
  PawnFilePage.Add('PawnIO installer:', 'Programs (*.exe)|*.exe|All files (*.*)|*.*', '.exe');
end;

function ShouldSkipPage(PageID: Integer): Boolean;
begin
  Result := False;
  if (SignalRgbPage <> nil) and (PageID = SignalRgbPage.ID) then Result := (DetSgInstalled = 'No');
  if (PawnChoicePage <> nil) and (PageID = PawnChoicePage.ID) then Result := PawnIoIsReady;
  if (PawnFilePage <> nil) and (PageID = PawnFilePage.ID) then Result := PawnIoIsReady or (not PawnChoicePage.Values[1]);
end;

function NextButtonClick(CurPageID: Integer): Boolean;
begin
  Result := True;
  if (PawnFilePage <> nil) and (CurPageID = PawnFilePage.ID) then
  begin
    if Trim(PawnFilePage.Values[0]) = '' then
    begin
      MsgBox('Pick the PawnIO installer you downloaded, or go Back and choose to skip fan control for now.', mbError, MB_OK);
      Result := False;
    end
    else if not FileExists(Trim(PawnFilePage.Values[0])) then
    begin
      MsgBox('That file does not exist. Pick the PawnIO installer you downloaded, or go Back and choose to skip fan control for now.', mbError, MB_OK);
      Result := False;
    end;
  end;
end;

function UpdateReadyMemo(Space, NewLine, MemoUserInfoInfo, MemoDirInfo, MemoTypeInfo, MemoComponentsInfo, MemoGroupInfo, MemoTasksInfo: String): String;
begin
  Result := MemoDirInfo + NewLine + NewLine + 'Fan control:' + NewLine;
  if DetPawnIo = 'Ready' then
    Result := Result + Space + 'Ready. PawnIO is already installed.' + NewLine
  else if DetPawnIo = 'NeedsModules' then
    Result := Result + Space + 'PawnIO is installed, but these files canvas-rgb needs for fans are missing: ' + DetPawnMissing +
      '. Until they are added, fan speeds stay on your motherboard''s own settings.' + NewLine
  else if GetPawnIoPath <> '' then
    Result := Result + Space + 'Set up now, using ' + GetPawnIoPath + NewLine
  else
    Result := Result + Space + 'Skipped for now. Fan speeds stay on your motherboard''s own settings.' + NewLine;

  Result := Result + NewLine + 'SignalRGB:' + NewLine;
  if DetSgInstalled = 'No' then
    Result := Result + Space + 'Not installed on this PC. Nothing to do.' + NewLine
  else if GetSignalRgb = 'Y' then
  begin
    Result := Result + Space + 'Stop it from starting with Windows';
    if DetSgRunning = '1' then Result := Result + ' and close it now';
    Result := Result + NewLine;
  end
  else
    Result := Result + Space + 'Leave it as it is.' + NewLine;
end;

// Remembers why Setup stopped before copying, then returns it for PrepareToInstall. An install folder
// this run made is taken away again, so "nothing was changed" holds: RemoveDir takes an empty folder
// only, and another try runs the folder check again (#46).
function PrepFail(const Text: String): String;
begin
  if FMadeInstallDir then RemoveDir(ExpandConstant('{app}'));
  FPrepError := Text;
  Result := Text;
end;

// The marker the first step (stop-canvas.ps1) wrote when it stopped a running service. It lives
// in the protected machine home, so only an administrator can write one.
function StoppedServiceMarkerPath: String;
begin
  Result := ExpandConstant('{commonappdata}\canvas-rgb\stopped-service.marker');
end;

// True when the marker says this run stopped a running service. The elevated step runs after the
// files were copied and finds the service already stopped, so it cannot know that for itself: the
// switch below hands the fact over, and a failure there starts the service again (#60).
function StoppedRunningService: Boolean;
var
  Text: AnsiString;
begin
  Result := False;
  if LoadStringFromFile(StoppedServiceMarkerPath, Text) then
    Result := Pos('stoppedByThisRun=yes', Utf8Decode(Text)) > 0;
end;

// The state an unfinished uninstall left behind (#64). The uninstall script writes it in the
// protected machine home: it says in plain words what was already removed, so the message below
// is true instead of "nothing was removed".
function UninstallStatePath: String;
begin
  Result := ExpandConstant('{commonappdata}\canvas-rgb\uninstall-state.marker');
end;

// The words the uninstall script left behind, or '' when there is none.
function UninstallStateWords: String;
var
  Text: AnsiString;
begin
  Result := '';
  if LoadStringFromFile(UninstallStatePath, Text) then
  begin
    Result := Utf8Decode(Text);
    if (Length(Result) > 0) and (Result[1] = #65279) then Result := Copy(Result, 2, MaxInt);
    Result := Trim(Result);
  end;
end;

// The plain sentence stop-canvas.ps1 left when it stopped a running service and could not start it
// again (#77). It lives in the same protected machine home as the other hand-off markers, and the
// final note below reads it through the same LoadStringFromFile/Utf8Decode channel.
function RestartFailedNotePath: String;
begin
  Result := ExpandConstant('{commonappdata}\canvas-rgb\restart-failed.marker');
end;

function RestartFailedNote: String;
var
  Text: AnsiString;
begin
  Result := '';
  if LoadStringFromFile(RestartFailedNotePath, Text) then
  begin
    Result := Utf8Decode(Text);
    if (Length(Result) > 0) and (Result[1] = #65279) then Result := Copy(Result, 2, MaxInt);
    Result := Trim(Result);
  end;
end;

// Why the Visual C++ runtime step stopped Setup, by install-vcredist.ps1's exit code (#1098). It
// runs before anything is stopped or copied.
function VcRuntimeFailure(Code: Integer): String;
var
  Lead: String;
begin
  Lead := 'Setup needs Microsoft''s Visual C++ runtime';
  if Code = 20001 then
    Result := Lead + ' and could not download it. canvas-rgb was not installed or changed. Check your internet connection and run setup again.'
  else if Code = 20002 then
    Result := Lead + '. The file it downloaded is not signed by Microsoft, so it was not run. canvas-rgb was not installed or changed. Run setup again later.'
  else if Code = 20003 then
    Result := Lead + '. Microsoft''s installer did not finish in 15 minutes and may still be running. Wait for it to finish, restart your PC if needed, then run setup again.'
  else if Code = 20004 then
    Result := Lead + '. Microsoft''s installer finished, but some of its files are still missing. canvas-rgb was not installed or changed. Restart your PC, then run setup again.'
  else if Code = 1618 then
    Result := Lead + '. Another installation is running on this PC. canvas-rgb was not installed or changed. Finish it, then run setup again.'
  else
    Result := Lead + ' and could not install it (code ' + IntToStr(Code) + '). canvas-rgb was not installed or changed. Run setup again.';
end;

// Before any file is copied: fetch and verify OpenRGB (nothing is changed if this fails), then stop a running install.
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Code: Integer;
  Dl, Log, DirLog, Args: String;
begin
  // A wizard can come here again after Back: nothing from the earlier try counts.
  FMadeInstallDir := False;
  FPrepError := '';
  Result := '';
  Log := ExpandConstant('{tmp}\canvas-rgb-prepare.log');
  ExtractTemporaryFile('lib.ps1');
  ExtractTemporaryFile('check-install-dir.ps1');
  ExtractTemporaryFile('restart-canvas.ps1');
  ExtractTemporaryFile('preflight.ps1');
  ExtractTemporaryFile('stop-canvas.ps1');
  ExtractTemporaryFile('fetch-openrgb.ps1');
  ExtractTemporaryFile('openrgb.lock.json');
  ExtractTemporaryFile('install-vcredist.ps1');

  // Every check that can fail early runs here, before any file is copied. A non-empty result stops
  // Setup on the Preparing to Install page with exit code 7 ("cannot proceed with installation").
  WizardForm.PreparingLabel.Caption := 'Checking this PC...';
  Args := '-LogFile "' + Log + '"';
  if GetPawnIoPath <> '' then Args := Args + ' -PawnIoInstaller "' + GetPawnIoPath + '"';
  if IsServiceUpdateRun then Args := Args + ' -ServiceUpdate';
  if not RunPs(ExpandConstant('{tmp}\preflight.ps1'), Args, False, Code) or (Code <> 0) then
  begin
    Result := PrepFail('Setup found a problem before copying anything. canvas-rgb was not installed or changed.' + #13#10 + #13#10 + LogReason(Log));
    Exit;
  end;

  // The install folder runs code as SYSTEM (the service, OpenRGB, these scripts), so it must be a folder only
  // administrators can change. This locks it first, then refuses on anything a user could write, before
  // any file is copied and before anything is downloaded or stopped (#46). A refusal never deletes or
  // takes over a thing; it names the folder and what is wrong.
  WizardForm.PreparingLabel.Caption := 'Checking the install folder...';
  DirLog := ExpandConstant('{tmp}\canvas-rgb-dircheck.log');
  FMadeInstallDir := not DirExists(ExpandConstant('{app}'));
  if not RunPs(ExpandConstant('{tmp}\check-install-dir.ps1'), '-InstallDir "' + ExpandConstant('{app}') + '" -Mode Install -LogFile "' + DirLog + '"', False, Code) or (Code <> 0) then
  begin
    Result := PrepFail('Setup cannot use this install folder, and nothing was copied.' + #13#10 + #13#10 + LogReason(DirLog));
    Exit;
  end;

  WizardForm.PreparingLabel.Caption := 'Downloading the lighting component (OpenRGB) and checking it is genuine...';
  Dl := ExpandConstant('{tmp}\openrgb-dl');
  if not RunPs(ExpandConstant('{tmp}\fetch-openrgb.ps1'), '-OutDir "' + Dl + '" -LogFile "' + Log + '"', False, Code) or (Code <> 0) then
  begin
    Result := PrepFail('Setup could not download the lighting component (OpenRGB), or it did not pass its safety check (code ' + IntToStr(Code) + '). canvas-rgb was not installed or changed. Check your internet connection and run setup again.');
    Exit;
  end;
  if not LoadStringFromFile(Dl + '\zip-path.txt', FOpenRgbZip) then
  begin
    Result := PrepFail('The lighting component (OpenRGB) download left no file behind. canvas-rgb was not installed or changed.');
    Exit;
  end;

  // Our programs and OpenRGB need Microsoft's runtime; a PC that has it downloads nothing (#1098).
  WizardForm.PreparingLabel.Caption := 'Checking for Microsoft''s Visual C++ runtime...';
  if not RunPs(ExpandConstant('{tmp}\install-vcredist.ps1'), '-OutDir "' + ExpandConstant('{tmp}\vcredist') + '" -LogFile "' + Log + '"', False, Code) or ((Code <> 0) and (Code <> 3010)) then
  begin
    Result := PrepFail(VcRuntimeFailure(Code));
    Exit;
  end;
  if Code = 3010 then FRestartNeeded := True;

  WizardForm.PreparingLabel.Caption := 'Closing canvas-rgb if it is running...';
  // A marker from an earlier run says nothing about this one.
  DeleteFile(StoppedServiceMarkerPath);
  DeleteFile(RestartFailedNotePath);
  FStopStepRan := True;
  if not RunPs(ExpandConstant('{tmp}\stop-canvas.ps1'), '-LogFile "' + Log + '" -InstallDir "' + ExpandConstant('{app}') + '"', False, Code) or (Code <> 0) then
  begin
    // Nothing was copied: the checks above all ran before a single file was touched. What was
    // stopped and what was not is in the log.
    Result := PrepFail('Setup could not close everything it has to replace (code ' + IntToStr(Code) + '). Nothing was copied.' + #13#10 + #13#10 + LogReason(Log));
    Exit;
  end;

  // Did that stop a running service? The marker in the machine home says so, and the switch below
  // hands the fact to the elevated step: it runs after the files were copied, finds the service
  // already stopped, and cannot see that for itself (#60).
  FStoppedRunningService := StoppedRunningService();
  DeleteFile(StoppedServiceMarkerPath);
#ifdef TestFailures
  if FailAt('prepare') then
  begin
    Result := PrepFail('Test failure: setup stopped after closing canvas-rgb (/FAIL=prepare).');
    Exit;
  end;
#endif
  // An earlier run's result file stays until this run writes its own: a repair that is killed
  // here must not look like one that finished. The tray reads only a report newer than its start.
end;

// Escapes a string for the result file (a JSON string without its quotes): backslash, quote, and every
// character below 0x20 as \u00XX.
function JsonEscape(const S: String): String;
var
  I, N: Integer;
  C: String;
begin
  Result := '';
  for I := 1 to Length(S) do
  begin
    C := Copy(S, I, 1);
    N := Ord(S[I]);
    if (C = '\') or (C = '"') then Result := Result + '\' + C
    else if N < 32 then Result := Result + '\u00' + Copy('0123456789abcdef', (N div 16) + 1, 1) + Copy('0123456789abcdef', (N mod 16) + 1, 1)
    else Result := Result + C;
  end;
end;

// The result file a /UPDATE run leaves for the tray and the service ({app}\update-result.json).
// It is written twice: as "did not finish" when the copy starts, so a setup that is killed is not
// taken for a finished one, and with the outcome at the end.
procedure WriteUpdateResult(Ok: Boolean; const Msg: String);
var
  Json: String;
  Lines: TArrayOfString;
begin
  Json := '{"version":"{#AppVersion}","ok":';
  if Ok then Json := Json + 'true' else Json := Json + 'false';
  Json := Json + ',"code":' + IntToStr(FFailCode) + ',"message":"' + JsonEscape(Msg) + '"}';
  // The plain save-string function takes an AnsiString (jrsoftware.org/ishelp/topic_scriptfunctions.htm),
  // so a non-ASCII message would be cut to the system code page. This writes UTF-8 with no BOM.
  SetArrayLength(Lines, 1);
  Lines[0] := Json;
  SaveStringsToUTF8FileWithoutBOM(ExpandConstant('{app}\update-result.json'), Lines, False);
end;

// Before the first file is copied: an installed service is set not to start with Windows until the
// folder holds a whole set again, so a setup that is killed (power cut, restart, ended process)
// leaves no mix to be started. Success sets it back.
procedure HoldService;
var
  Code: Integer;
begin
  // token: Exec runs as Setup's own administrator token; the script only changes the start type.
  Exec(PsExe, '-NoProfile -ExecutionPolicy Bypass -File "' + ExpandConstant('{tmp}\restart-canvas.ps1') + '" -HoldOnly' +
    ' -LogFile "' + ExpandConstant('{tmp}\canvas-rgb-restart.log') + '"', ExpandConstant('{sys}'), SW_HIDE, ewWaitUntilTerminated, Code);
end;

// While this is held, the report below is not final and the tray does not settle it as failed
// (#950). No sharing, so a second open fails; Windows drops the handle however Setup ends. Setup
// goes on without it: the tray then reads the report as it stands.
procedure HoldRunningLock;
begin
  try
    FRunningLock := TFileStream.Create(ExpandConstant('{app}\update-running.lock'), fmCreate or fmShareExclusive);
  except
    FRunningLock := nil;
  end;
end;

// After the files are in {app}: the elevated machine-wide script, then the per-user script as the logged-in
// user (ExecAsOriginalUser: HKCU and %APPDATA% belong to the person who started setup), then the daemon.
procedure CurStepChanged(CurStep: TSetupStep);
var
  Code: Integer;
  Log, Args, Pawn: String;
  Ran: Boolean;
begin
  if CurStep = ssInstall then
  begin
    // Inno's copy of the files starts here: from now on the install folder holds a mix of the old
    // and the new files. The service must not be started from that: it could run the wrong
    // program. The fans then stay on the motherboard's own curve, which is safe (#65).
    FCopyStarted := True;
    HoldService;
    if IsUpdateRun then
    begin
      HoldRunningLock;
      WriteUpdateResult(False, 'canvas-rgb setup did not finish. Run setup again.');
    end;
    Exit;
  end;
  if CurStep <> ssPostInstall then Exit;
  // The elevated step is flagged below, once it has actually started. When it runs and fails it
  // starts the service again itself (it is told what the first step stopped), so the restart in
  // DeinitializeSetup must not start it a second time. When it could not even be launched
  // nothing started the service, so the flag stays false and the restart decides (#65).
  Log := ExpandConstant('{tmp}\canvas-rgb-setup-elevated.log');
  Args := '-PayloadDir "' + ExpandConstant('{app}') + '" -InstallDir "' + ExpandConstant('{app}') + '" -InnoMode' +
          ' -OpenRgbZip "' + Trim(Utf8Decode(FOpenRgbZip)) + '" -DisableSignalRgb ' + GetSignalRgb + ' -LogFile "' + Log + '"';
  Pawn := GetPawnIoPath;
  if Pawn <> '' then Args := Args + ' -PawnIoInstaller "' + Pawn + '"';
  // The first step stopped a running service before the files were copied. This step finds the
  // service stopped and cannot see that, so the switch hands it over: a failure here starts the
  // service again instead of leaving canvas-rgb down with the fans on the motherboard's own
  // settings (#60).
  if FStoppedRunningService then Args := Args + ' -StoppedRunningService';

  WizardForm.StatusLabel.Caption := 'Setting up canvas-rgb to run in the background...';
  Ran := RunPs(ExpandConstant('{app}\installer\setup-elevated.ps1'), Args, False, Code);
  if Ran then FElevatedStepRan := True;
#ifdef TestFailures
  if FailAt('elev' + 'ated') then Code := 1;
#endif
  if (not Ran) or (Code <> 0) then
  begin
    FFailCode := 10;
    FFailText := 'Setup could not finish installing the background part of canvas-rgb (code ' + IntToStr(Code) + '). It may not be running, and your account settings were not set up. Run this setup again.' + #13#10 + #13#10 + LogReason(Log);
    SuppressibleMsgBox(FFailText, mbError, MB_OK, IDOK);
    Exit;
  end;

  { /SERVICEUPDATE: setup runs as SYSTEM, so ExecAsOriginalUser would run the per-user script as SYSTEM and
    write SYSTEM's HKCU and profile. The service runs setup-user.ps1 as the console user after setup ends. The
    elevated script above still counts, so the run is ok. }
  if not IsServiceUpdateRun then
  begin
    WizardForm.StatusLabel.Caption := 'Setting up canvas-rgb for your account...';
    Args := '-InstallDir "' + ExpandConstant('{app}') + '" -SignalRgb ' + GetSignalRgb;
    Ran := RunPs(ExpandConstant('{app}\installer\setup-user.ps1'), Args, True, Code);
#ifdef TestFailures
    if FailAt('user') then Code := 1;
#endif
    if (not Ran) or ((Code <> 0) and (Code <> 3)) then
    begin
      FFailCode := 11;
      FFailText := 'Setup could not set up canvas-rgb for your account (code ' + IntToStr(Code) + '). The background part is installed. Run this setup again to finish.';
      SuppressibleMsgBox(FFailText, mbError, MB_OK, IDOK);
      Exit;
    end;
    // Exit 3: all done, except that SignalRGB was left on because its saved start-up record is unreadable.
    if Code = 3 then
      SuppressibleMsgBox('canvas-rgb is set up, but SignalRGB still starts with Windows. The saved record of its start-up setting cannot be read, so setup changed nothing there. You can turn SignalRGB off in Task Manager, under Startup apps.', mbInformation, MB_OK, IDOK);
  end;
  FScriptsOk := True;
  // Before the tray starts: it reads the report, which still says "did not finish" (#950).
  // The tray shows no message for an update that finished, so a restart it needs is recorded here
  // and in the setup log (DeinitializeSetup).
  Args := '';
  if FRestartNeeded then Args := 'Restart your PC to finish setting up canvas-rgb.';
  if IsUpdateRun then WriteUpdateResult(True, Args);
  { The service owns launching the daemon (in the user's session). Starting canvas-rgbd.exe here raced it:
    the service's daemon then failed to bind the API (os error 10048) and was refused as not the launched one. }
  { The tray, in the user's session. ShouldLaunchTrayOnFinish (above) says which runs start it here;
    the wizard does it through the ticked "Launch canvas-rgb" ([Run], --onboard, which silent runs
    skip). The tray is single-instance, so a stray second launch only focuses it. }
  { /UPDATE (the tray updating itself, or a by-hand update) relaunches it with --after-update under
    both /SILENT and /VERYSILENT: it starts quietly, with no window. A plain /VERYSILENT run starts
    nothing (#552). }
  { /SERVICEUPDATE never relaunches the tray from here (the original user is SYSTEM): the service starts it. }
  if ShouldLaunchTrayOnFinish(WizardSilent, IsVerySilent, IsUpdateRun, IsServiceUpdateRun) then
  begin
    // token: ExecAsOriginalUser starts the tray as the person who started Setup. That is the non-elevated user
    // only because the tray starts Setup unelevated and Setup raises itself (#28): never start Setup with an
    // elevating verb. A /SERVICEUPDATE never reaches this block: the service starts the tray as the console user.
    if IsUpdateRun then
      ExecAsOriginalUser(ExpandConstant('{app}\canvas-rgb.exe'), '--after-update', ExpandConstant('{app}'), SW_SHOWNORMAL, ewNoWait, Code)
    else
      ExecAsOriginalUser(ExpandConstant('{app}\canvas-rgb.exe'), '--onboard', ExpandConstant('{app}'), SW_SHOWNORMAL, ewNoWait, Code);
  end;
end;

// A post-copy failure cannot undo the copied files (Abort there is not documented to exit Setup, and a
// rollback would delete the exes the service points at). Setup instead ends on a failure page with a
// non-zero exit code: GetCustomSetupExitCode is called when Setup ran to completion and would return 0.
function GetCustomSetupExitCode: Integer;
begin
  Result := FFailCode;
end;

procedure CurPageChanged(CurPageID: Integer);
var
  Restart: String;
begin
  if (CurPageID = wpFinished) and (FFailCode <> 0) then
  begin
    Restart := '';
    if FRestartNeeded then Restart := 'Restart your PC to finish setting up canvas-rgb.' + #13#10 + #13#10;
    WizardForm.FinishedHeadingLabel.Caption := 'canvas-rgb setup did not finish';
    WizardForm.FinishedLabel.Caption := Restart + FFailText;
    // The label keeps the height of Inno's own short text, and cut off what came after it.
    WizardForm.FinishedLabel.AdjustHeight;
  end;
  if (CurPageID = wpFinished) and FRestartNeeded and (FFailCode = 0) then
  begin
    WizardForm.FinishedLabel.Caption := WizardForm.FinishedLabel.Caption + #13#10 + #13#10 + 'Restart your PC to finish setting up canvas-rgb.';
    // The launch checkbox sits below the label, so it moves down with it.
    WizardForm.FinishedLabel.AdjustHeight;
    WizardForm.RunList.Top := WizardForm.FinishedLabel.Top + WizardForm.FinishedLabel.Height + ScaleY(12);
  end;
end;

// Copies this run's logs, and the report script, into the protected canvas-rgb data folder (#1099):
// {tmp} is deleted at the end, and another account could not read it. True when they are there.
function KeepSetupLogs: Boolean;
var
  Code: Integer;
begin
  Result := False;
  try
    ExtractTemporaryFile('lib.ps1');
    ExtractTemporaryFile('setup-report.ps1');
    Result := RunPs(ExpandConstant('{tmp}\setup-report.ps1'), '-Collect -LogDir "' + ExpandConstant('{tmp}') +
      '" -SetupLog "' + ExpandConstant('{log}') + '"', False, Code) and (Code = 0);
  except
    // Setup is ending with a failure already. Without the logs, no report is offered.
    Result := False;
  end;
end;

// Setup exits 5 when the copy was cancelled, or Abort was chosen in a Retry box, and says so only in
// its log. Read from the kept copy: Setup holds its own log open.
function CopyWasCancelled: Boolean;
var
  Text: AnsiString;
begin
  Result := LoadStringFromFile(ExpandConstant('{commonappdata}\canvas-rgb\logs\setup\setup.log'), Text) and
    (Pos('User canceled the installation process.', String(Text)) > 0);
end;

// Only for a run someone is watching. The report is made as the person, and nothing is sent.
procedure OfferSetupReport;
var
  Code, FailCode: Integer;
  Home: String;
  Ran: Boolean;
begin
  if SuppressibleMsgBox('Setup did not finish. Make a report you can post on GitHub? Nothing is sent by itself.',
      mbConfirmation, MB_YESNO, IDNO) <> IDYES then Exit;
  // Setup's own codes: 10 and 11 from the steps after the copy, 7 stopped before it, 4 during it.
  FailCode := FFailCode;
  if FailCode = 0 then
    if FPrepError <> '' then FailCode := 7
    else if CopyWasCancelled then FailCode := 5
    else FailCode := 4;
  Home := ExpandConstant('{commonappdata}\canvas-rgb');
  // token: ExecAsOriginalUser, so the folder lands on the person's own Desktop. When Setup was started
  // as administrator it is still elevated: the script then writes beside itself, not on the Desktop, and
  // opens nothing itself (exit 3 or the shell).
  Ran := RunPs(Home + '\setup-report\setup-report.ps1', '-LogDir "' + Home + '\logs\setup" -Version "{#AppVersion}" -Code ' +
      IntToStr(FailCode) + ' -Open', True, Code);
  if Ran and (Code = 3) then
    // Exit 3 comes from an elevated run only, and that one writes into the protected folder.
    SuppressibleMsgBox('The report is in ' + Home + '\setup-report\canvas-rgb setup report. To post it, open this address in your browser:' + #13#10 + #13#10 +
      'https://github.com/iAmChumby/canvas-rgb/issues/new?template=setup_report.yml&version={#AppVersion}&code=' + IntToStr(FailCode), mbInformation, MB_OK, IDOK)
  else if Ran and (Code = 4) then
    SuppressibleMsgBox('The report was made, in the "canvas-rgb setup report" folder on your Desktop, but your browser did not start. To post it, open this address yourself:' + #13#10 + #13#10 +
      'https://github.com/iAmChumby/canvas-rgb/issues/new?template=setup_report.yml&version={#AppVersion}&code=' + IntToStr(FailCode), mbInformation, MB_OK, IDOK)
  else if (not Ran) or (Code <> 0) then
    SuppressibleMsgBox('The report could not be made. The setup logs are in ' + Home + '\logs\setup.', mbError, MB_OK, IDOK);
end;

// /UPDATE only. The tray that started this run is gone (stop-canvas.ps1 ends it), so the outcome goes in a
// file the next tray reads: {app}\update-result.json. It lives in {app} (admin-writable, user-readable)
// rather than in a user's profile: a profile folder here belongs to whoever approved the permission
// prompt, which is another account when a standard user typed an admin's password. On a failure the tray
// is started again (--after-update, quietly, under /SILENT and /VERYSILENT alike) so it can show the
// message; a tray that is still running ignores the second launch.
procedure DeinitializeSetup;
var
  Code: Integer;
  Ok, Failed, Kept: Boolean;
  Msg, Exe, Note: String;
  RestartCode: Integer;
begin
  try
    Ok := FScriptsOk;
    Note := '';
    { The install did not finish. If this run stopped a running service, the fans are on the
      motherboard's own settings until the service runs again, so it is started again now (#65).
      What came of that is said to the person: a service that could not be started, or one that
      was left stopped on purpose, is named as stopped, so the message is true. }
    if not Ok then
    begin
      // A restart stop-canvas.ps1 tried and failed is the most specific account of why canvas-rgb
      // is down: show its plain words instead of only the log tail (#77). The generic restart-code
      // note below is for the other failed restarts; it must not overwrite this one.
      // Only a marker this run wrote: a cancel or an earlier failure never reached the stop step, and
      // a marker left by an older run says nothing about this one.
      if FStopStepRan then Note := RestartFailedNote else Note := '';
      // A service update starts the service whatever the stop step noted: its start finishes the
      // update, so what this second try says is the current account (#950).
      if (Note = '') or IsServiceUpdateRun then
      begin
        // 3: nothing to start, so what the stop step noted still stands.
        RestartCode := RestartCanvasRgb;
        if RestartCode = 0 then
          Note := ''
        else if RestartCode = 4 then
          Note := 'canvas-rgb is stopped: the install folder may hold a mix of the old and the new files, and Windows could not be told not to start it. Run setup again before you restart your PC.'
        else if RestartCode = 2 then
          Note := 'canvas-rgb is stopped: the install folder may hold a mix of the old and the new files, so it was not started again. Your fans are on your motherboard''s own settings. Run setup again.'
        else if RestartCode = 1 then
          Note := 'canvas-rgb is stopped and could not be started again: your fans are on your motherboard''s own settings. Run setup again.';
      end;
    end;
    // Not an update: nothing else would tell the person that canvas-rgb is stopped.
    if (not IsUpdateRun) and (Note <> '') then SuppressibleMsgBox(Note, mbError, MB_OK, IDOK);
    // A Cancel in the wizard, or Windows 10, is not a failure to report (#1099). The logs are copied
    // after the restart above, so its log is among them.
    Failed := (not Ok) and ((FFailText <> '') or (FPrepError <> '') or FCopyStarted);
    Kept := False;
    if Failed then Kept := KeepSetupLogs;
    if Kept and (not WizardSilent) and (not IsUpdateRun) and (not IsServiceUpdateRun) then OfferSetupReport;
    // A run by hand that finished ends what an earlier failed update reported.
    if Ok and (not IsUpdateRun) then DeleteFile(ExpandConstant('{app}\update-result.json'));
    if not IsUpdateRun then Exit;
    Msg := '';
    if not Ok then
    begin
      if FFailText <> '' then Msg := FFailText
      else if FPrepError <> '' then Msg := FPrepError
      else Msg := 'Setup did not finish.';
      if Note <> '' then Msg := Msg + ' ' + Note;
      if Kept then Msg := Msg + ' The log is in ' + '%ProgramData%\canvas-rgb\logs\setup' + '.';
    end;
    if Ok and FRestartNeeded then
    begin
      Msg := 'Restart your PC to finish setting up canvas-rgb.';
      Log(Msg);
    end;
    WriteUpdateResult(Ok, Msg);
    // The report is final now. Released before the tray below is started, so it can settle it.
    if FRunningLock <> nil then
    begin
      FRunningLock.Free;
      FRunningLock := nil;
      DeleteFile(ExpandConstant('{app}\update-running.lock'));
    end;
    Exe := ExpandConstant('{app}\canvas-rgb.exe');
    // token: the original user's, non-elevated (see CurStepChanged).
    // /SERVICEUPDATE: the original user is SYSTEM, so no relaunch here; the service starts the tray.
    // A service update that did not finish gets its tray from the service, started above
    // (RestartCanvasRgb) once this setup ends. When the service was left stopped, the tray
    // shows update-result.json at the next sign-in.
    if (not Ok) and FileExists(Exe) and (not IsServiceUpdateRun) then
      ExecAsOriginalUser(Exe, '--after-update', ExpandConstant('{app}'), SW_SHOWNORMAL, ewNoWait, Code);
  except
    // The install folder is not set when Setup stopped very early: there is nothing to report to.
  end;
end;

// ---- uninstall: hand the fans to BIOS first, then Inno removes the files ----
// InitializeUninstall is the documented abort point ("Return False to abort Uninstall, True otherwise").
// In Inno's source it runs in the elevated second phase (the uninstaller respawns itself elevated, and a
// non-admin second phase aborts), before any file removal. It runs before Inno's own confirmation, so it
// asks first, and Inno's confirmation text (see [Messages]) says what has already happened.
function InitializeUninstall: Boolean;
var
  Code: Integer;
  ElevatedLog, Args, CheckLog, CheckScript, Msg: String;
  Ran: Boolean;
begin
  Result := True;
  FPurge := '';
  FInstallDirOk := False;
  // First of all, before anything in the install folder is run (the elevated script below runs
  // canvas-rgb-svc.exe as an administrator): the folder must be one only administrators can change.
  // The check runs from a protected copy in the machine home, never from {app}, which is the folder
  // being checked. An install made before this check was added has no copy, and a copy that does not pass the
  // validation below is treated the same way: its folder is then checked by the script embedded below
  // (AppCheckScript), never by code from {app}, and refused when it is not admin-only, with a message that
  // says how to fix it (#46).
  CheckLog := ExpandConstant('{tmp}\canvas-rgb-uninstall-dircheck.log');
  CheckScript := ExpandConstant('{commonappdata}\canvas-rgb\check\check-install-dir.ps1');
  // A copy that is there is validated first, with code that is not from there: its owner and the owner and kind of
  // the folders above it must be SYSTEM or Administrators, no junction or link, and nobody else may write to it.
  // A copy that fails that takes the same branch as a missing one below, so this never blocks the uninstall by
  // itself: AppCheckScript decides, exactly as it does when the copy is gone.
  Ran := False;
  Code := 1;
  if FileExists(CheckScript) then Ran := ProtectedCheckCopyPasses(Code);
  if not Ran then
  begin
    if AppIsUnderProgramFiles then
    begin
      // The protected copy is gone or did not pass. Before uninstall-elevated.ps1 (which lives in {app}) runs, {app} is
      // checked with code that is not from {app}: AppCheckScript.
      Ran := AppFolderPassesCheck(Code);
      if not Ran then
        SaveStringToFile(CheckLog, 'canvas-rgb cannot confirm that only administrators can change the folder it is installed in, or the check could not run. Nothing was removed or run. Fix the permissions on that folder yourself, or install canvas-rgb again into the default folder under Program Files and remove the old folder by hand.', False);
    end
    else
    begin
      SaveStringToFile(CheckLog, 'This copy of canvas-rgb is in a folder outside Program Files, and the safety check that setup keeps in the protected canvas-rgb data folder is missing or cannot be trusted, so the uninstaller cannot confirm that only administrators can change this folder. Nothing was removed or run. Install canvas-rgb again into the default folder under Program Files (the new install takes over from this one), then remove this old folder by hand.', False);
      Ran := False;
      Code := 1;
    end;
  end
  else
    Ran := RunPs(CheckScript, '-InstallDir "' + ExpandConstant('{app}') + '" -Mode Verify -LogFile "' + CheckLog + '"', False, Code);
  if not (Ran and (Code = 0)) then
  begin
    if not UninstallSilent then
      MsgBox('canvas-rgb cannot be removed from this folder.' + #13#10 + #13#10 + LogTail(CheckLog), mbError, MB_OK);
    Result := False;
    Exit;
  end;
  FInstallDirOk := True;
  if UninstallSilent then
  begin
    if Uppercase(GetParam('PURGE', 'N')) = 'Y' then FPurge := ' -PurgeConfig';
  end
  else
  begin
    if MsgBox('Remove canvas-rgb now?' + #13#10 + #13#10 +
        'First it stops running and gives the fans it controls back to your motherboard''s own settings. If that fails, nothing is deleted.',
        mbConfirmation, MB_YESNO or MB_DEFBUTTON2) <> IDYES then
    begin
      Result := False;
      Exit;
    end;
    if MsgBox('Also delete your canvas-rgb data?' + #13#10 +
        'This deletes your settings, saved fan settings, logs, diagnostics files, tray preferences, window position, and saved editor data.' + #13#10 +
        'Choose No to keep them for a later reinstall.', mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
      FPurge := ' -PurgeConfig';
  end;

  ElevatedLog := ExpandConstant('{tmp}\canvas-rgb-uninstall-elevated.log');
  Args := '-InstallDir "' + ExpandConstant('{app}') + '" -InnoMode -LogFile "' + ElevatedLog + '"' + FPurge;
  // A state file from an earlier uninstall says nothing about this one.
  DeleteFile(UninstallStatePath);
  Ran := RunPs(ExpandConstant('{app}\installer\uninstall-elevated.ps1'), Args, False, Code);
  if Ran and (Code = 3) then
  begin
    // Exit 3: the elevated work finished, except that an OpenRGB was still running, so the
    // folder it holds was kept whole instead of being deleted half way (#60).
    if not UninstallSilent then
      MsgBox('canvas-rgb is being removed, except one thing: an OpenRGB is still running, so its folder was kept whole and not deleted. Close OpenRGB (or restart the PC) and remove that folder by hand.' + #13#10 + #13#10 +
        LogTail(ElevatedLog), mbInformation, MB_OK);
  end
  else if Ran and (Code = 2) then
  begin
    // Exit 2: the elevated work finished, except the SignalRGB service start type (its restore record is unreadable and kept).
    // The service is already gone, so the uninstall carries on; say what was not restored.
    if not UninstallSilent then
      MsgBox('canvas-rgb is being removed, except one thing: SignalRGB''s start-up setting was not put back (its saved record is unreadable, so it was kept).' + #13#10 + #13#10 +
        LogTail(ElevatedLog), mbInformation, MB_OK);
  end
  else if (not Ran) or (Code <> 0) then
  begin
    // The uninstall can fail half way: the service or the files can already be gone (#64). The
    // script writes down what it removed, and that is what is said here. Only when it wrote
    // nothing (it failed before the machine home existed) and nothing was removed is the old
    // "nothing was removed" true.
    if not UninstallSilent then
    begin
      Msg := UninstallStateWords();
      if Msg = '' then
      begin
        // Only exit 1 means that nothing was removed. Every other code means the state is
        // unknown (the machine home would not take the state file), so the wrapper must not
        // claim that nothing was removed (#64).
        if Code = 1 then
          Msg := 'canvas-rgb was not removed: the uninstall stopped before anything was taken away. Nothing was removed. The log below says what happened.'
        else
          Msg := 'canvas-rgb was not removed cleanly, and Setup cannot tell what the uninstall had already done. The log below says what happened.';
      end;
      MsgBox(Msg + #13#10 + #13#10 + LogTail(ElevatedLog), mbError, MB_OK);
    end;
    Result := False;
  end;
end;

// After Inno's confirmation, before it removes files: the per-user cleanup. ExecAsOriginalUser is not
// supported at uninstall time, so this runs in the elevated uninstaller (right when the user elevated their own account).
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Code: Integer;
begin
  if CurUninstallStep <> usUninstall then Exit;
  // Nothing from the install folder runs unless the check in InitializeUninstall passed (#46).
  if not FInstallDirOk then Exit;
  if not RunPs(ExpandConstant('{app}\installer\uninstall-user.ps1'),
      '-InstallDir "' + ExpandConstant('{app}') + '"' + FPurge, False, Code) or (Code <> 0) then
    SuppressibleMsgBox('Cleaning up your account settings did not finish (code ' + IntToStr(Code) + '). The program files are still removed.',
      mbError, MB_OK, IDOK);
end;
