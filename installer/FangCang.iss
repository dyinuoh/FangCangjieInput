; SPDX-License-Identifier: GPL-3.0-or-later
; 方倉輸入法安裝程式（Inno Setup 6.3 以上）。
; 由 installer\build-installer.ps1 編譯：ISCC /DAppVersion=<版本> installer\FangCang.iss
;
; 安裝內容：
;   C:\Program Files\FangCang\        x64 DLL、方倉助手 FangCang.exe、data\system.fcd、授權文件
;   C:\Program Files (x86)\FangCang\  x86 DLL（給 32 位元程式）、data\system.fcd
; 兩個 DLL 各以對應架構的 regsvr32 註冊（DLL 內呼叫 RegisterProfile）。
;
; 更新：DLL 與詞庫幾乎總是被某個程式載入中，不能直接覆蓋。安裝前把舊檔改名為
; *.old-<時間>，並排定重新開機時刪除；新開的程式立刻用新版，已開的程式重新啟動後才換。

#ifndef AppVersion
  #error 請以 /DAppVersion=<版本> 編譯（build-installer.ps1 會從 Cargo.toml 讀出）
#endif
#define BuildDir AddBackslash(SourcePath) + "..\build"
#define RepoDir AddBackslash(SourcePath) + ".."

[Setup]
AppId={{5F0C1D62-3C7E-4E2B-9A4D-8B1E6F2A7C35}
AppName=方倉輸入法
AppVersion={#AppVersion}
AppVerName=方倉輸入法 {#AppVersion}
AppPublisher=方倉輸入法 contributors
AppPublisherURL=https://github.com/dyinuoh/FangCangjieInput
AppSupportURL=https://github.com/dyinuoh/FangCangjieInput/issues
AppUpdatesURL=https://github.com/dyinuoh/FangCangjieInput/releases
VersionInfoVersion={#AppVersion}
VersionInfoDescription=方倉輸入法安裝程式
DefaultDirName={commonpf64}\FangCang
DisableDirPage=yes
DisableProgramGroupPage=yes
UsePreviousAppDir=no
PrivilegesRequired=admin
; 目前只建 x64 與 x86 DLL；ARM64 機器上的原生 ARM64 程式載入不了 x64 DLL，先不支援。
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
MinVersion=10.0.22000
; DLL 被所有用到輸入法的程式載入：不要用重新啟動管理員關掉它們，改用改名的方式更新。
CloseApplications=no
RestartApplications=no
LicenseFile={#RepoDir}\LICENSE
SetupIconFile={#RepoDir}\tip\res\fangcang.ico
UninstallDisplayIcon={app}\FangCang.exe
UninstallDisplayName=方倉輸入法
WizardStyle=modern
OutputDir={#BuildDir}\installer
OutputBaseFilename=FangCang-Setup-{#AppVersion}
Compression=lzma2/max
SolidCompression=yes

[Languages]
#if FileExists(AddBackslash(SourcePath) + "ChineseTraditional.isl")
Name: "cht"; MessagesFile: "ChineseTraditional.isl"
#else
Name: "en"; MessagesFile: "compiler:Default.isl"
#endif

[Tasks]
Name: "addtip"; Description: "把方倉加入目前使用者的輸入法清單（中文（台灣））"

[Files]
; 64 位元
Source: "{#BuildDir}\x64\Release\FangCang.dll"; DestDir: "{commonpf64}\FangCang"; Flags: ignoreversion regserver 64bit uninsrestartdelete
Source: "{#BuildDir}\x64\Release\FangCang.exe"; DestDir: "{commonpf64}\FangCang"; Flags: ignoreversion
Source: "{#BuildDir}\data\system.fcd"; DestDir: "{commonpf64}\FangCang\data"; Flags: ignoreversion uninsrestartdelete
Source: "{#RepoDir}\LICENSE"; DestDir: "{commonpf64}\FangCang"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "{#RepoDir}\data\LICENSES.md"; DestDir: "{commonpf64}\FangCang"; DestName: "第三方授權.md"; Flags: ignoreversion
Source: "{#RepoDir}\data\licenses\*"; DestDir: "{commonpf64}\FangCang\licenses"; Flags: ignoreversion
Source: "{#RepoDir}\docs\release\使用說明.txt"; DestDir: "{commonpf64}\FangCang"; Flags: ignoreversion isreadme
; 32 位元（給 32 位元程式載入）
Source: "{#BuildDir}\x86\Release\FangCang.dll"; DestDir: "{commonpf32}\FangCang"; Flags: ignoreversion regserver 32bit uninsrestartdelete
Source: "{#BuildDir}\data\system.fcd"; DestDir: "{commonpf32}\FangCang\data"; Flags: ignoreversion uninsrestartdelete

[Icons]
Name: "{autoprograms}\方倉助手"; Filename: "{commonpf64}\FangCang\FangCang.exe"; Comment: "方倉輸入法的選項與使用者詞"

[Run]
; 以安裝者本人（非系統管理員帳號）身分：開機啟動方倉助手、建立使用者資料夾，並可加入輸入法清單。
Filename: "{commonpf64}\FangCang\FangCang.exe"; Parameters: "--setup --add-tip"; Tasks: addtip; Flags: runasoriginaluser waituntilterminated; StatusMsg: "正在設定目前的使用者…"
Filename: "{commonpf64}\FangCang\FangCang.exe"; Parameters: "--setup"; Tasks: not addtip; Flags: runasoriginaluser waituntilterminated; StatusMsg: "正在設定目前的使用者…"
Filename: "{commonpf64}\FangCang\FangCang.exe"; Parameters: "--background"; Flags: runasoriginaluser nowait
Filename: "{commonpf64}\FangCang\FangCang.exe"; Description: "開啟方倉助手（選項與使用者詞）"; Flags: runasoriginaluser nowait postinstall skipifsilent unchecked

[UninstallRun]
Filename: "{commonpf64}\FangCang\FangCang.exe"; Parameters: "--cleanup"; RunOnceId: "FangCangCleanup"; Flags: runhidden waituntilterminated
Filename: "{sys}\taskkill.exe"; Parameters: "/F /IM FangCang.exe"; RunOnceId: "FangCangStopHelper"; Flags: runhidden waituntilterminated

[UninstallDelete]
Type: files; Name: "{commonpf64}\FangCang\*.old-*"
Type: files; Name: "{commonpf64}\FangCang\data\*.old-*"
Type: files; Name: "{commonpf32}\FangCang\*.old-*"
Type: files; Name: "{commonpf32}\FangCang\data\*.old-*"

[Code]
const
  MOVEFILE_DELAY_UNTIL_REBOOT = 4;

// 第二個參數傳 0（NULL）表示重新開機時刪除。
function MoveFileExDelete(lpExistingFileName: String; lpNewFileName: Integer; dwFlags: Cardinal): Boolean;
  external 'MoveFileExW@kernel32.dll stdcall';

// 沒在使用就刪掉；使用中就改名，並排定重新開機時刪除。
procedure SetAside(const FileName: String);
var
  Old: String;
begin
  if not FileExists(FileName) then
    Exit;
  if DeleteFile(FileName) then
    Exit;
  Old := FileName + '.old-' + GetDateTimeString('yyyymmddhhnnss', #0, #0);
  if RenameFile(FileName, Old) then begin
    Log('使用中，已改名：' + Old);
    MoveFileExDelete(Old, 0, MOVEFILE_DELAY_UNTIL_REBOOT);
  end else
    Log('無法改名：' + FileName);
end;

procedure StopHelper;
var
  Code: Integer;
begin
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM FangCang.exe', '', SW_HIDE, ewWaitUntilTerminated, Code);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssInstall then begin
    StopHelper;
    SetAside(ExpandConstant('{commonpf64}\FangCang\FangCang.dll'));
    SetAside(ExpandConstant('{commonpf64}\FangCang\data\system.fcd'));
    SetAside(ExpandConstant('{commonpf32}\FangCang\FangCang.dll'));
    SetAside(ExpandConstant('{commonpf32}\FangCang\data\system.fcd'));
  end;
end;
