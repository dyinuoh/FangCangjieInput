# SPDX-License-Identifier: GPL-3.0-or-later
#Requires -RunAsAdministrator
<#
.SYNOPSIS
  開發用安裝：把 build.ps1 的輸出複製到 Program Files 並註冊輸入法。正式安裝程式（Inno Setup）在 M4 做。

.DESCRIPTION
  1. x64 DLL 與詞庫 → C:\Program Files\FangCang\
     x86 DLL 與詞庫 → C:\Program Files (x86)\FangCang\
     （放 Program Files 是為了讓 UWP／WinUI 等 AppContainer 程式也能讀取。）
  2. 以對應架構的 regsvr32 註冊（DLL 內呼叫 ITfInputProcessorProfileMgr::RegisterProfile）。
  3. 加上 -AddToLanguageList 時，順便把方倉加入目前使用者的「中文（台灣）」輸入法清單；
     不加則請到「設定 > 時間與語言 > 語言與地區 > 中文（台灣）> 語言選項 > 新增鍵盤」自行加入。

  DLL 正被程式載入時無法覆蓋：舊檔會改名為 FangCang.dll.old-<時間>，已開啟的程式重新啟動後才會用新版。
  舊檔可在重新開機後手動刪除。

.EXAMPLE
  ./installer/dev-install.ps1 -AddToLanguageList
#>
[CmdletBinding()]
param(
    [ValidateSet('Release', 'Debug')]
    [string]$Configuration = 'Release',
    [switch]$AddToLanguageList
)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$tipId = '0404:{12EAA442-CE24-4757-8E2A-37F5AAAD9481}{9B13E31A-A13E-4D9D-8579-BC5A2F69568F}'

$targets = @(
    @{ Arch = 'x64'; Dest = Join-Path $env:ProgramFiles 'FangCang'; RegSvr = Join-Path $env:windir 'System32\regsvr32.exe' },
    @{ Arch = 'x86'; Dest = Join-Path ${env:ProgramFiles(x86)} 'FangCang'; RegSvr = Join-Path $env:windir 'SysWOW64\regsvr32.exe' }
)

foreach ($t in $targets) {
    $src = Join-Path $root "build\$($t.Arch)\$Configuration"
    $dll = Join-Path $src 'FangCang.dll'
    $dict = Join-Path $src 'data\system.fcd'
    if (-not (Test-Path $dll) -or -not (Test-Path $dict)) {
        throw "找不到 $dll 或 $dict，請先執行 ./build.ps1 -Configuration $Configuration"
    }

    New-Item -ItemType Directory -Force (Join-Path $t.Dest 'data') | Out-Null
    $destDll = Join-Path $t.Dest 'FangCang.dll'
    if (Test-Path $destDll) {
        try {
            Copy-Item $dll $destDll -Force
        } catch {
            $old = "$destDll.old-$(Get-Date -Format yyyyMMddHHmmss)"
            Rename-Item $destDll $old
            Copy-Item $dll $destDll
            Write-Host "  舊 DLL 使用中，已改名為 $(Split-Path $old -Leaf)"
        }
    } else {
        Copy-Item $dll $destDll
    }
    Copy-Item $dict (Join-Path $t.Dest 'data\system.fcd') -Force
    # 方倉助手（只有 x64 版）：執行中時先關掉再覆蓋。
    $helper = Join-Path $src 'FangCang.exe'
    if (Test-Path $helper) {
        Get-Process FangCang -ErrorAction SilentlyContinue | Stop-Process -Force
        Start-Sleep -Milliseconds 300
        Copy-Item $helper (Join-Path $t.Dest 'FangCang.exe') -Force
        Write-Host "  已複製方倉助手：$(Join-Path $t.Dest 'FangCang.exe')"
    }

    $p = Start-Process $t.RegSvr -ArgumentList '/s', "`"$destDll`"" -Wait -PassThru
    if ($p.ExitCode -ne 0) { throw "$($t.Arch) 註冊失敗（regsvr32 結束代碼 $($p.ExitCode)）" }
    Write-Host "已安裝並註冊 $($t.Arch)：$destDll" -ForegroundColor Green
}

if ($AddToLanguageList) {
    $list = Get-WinUserLanguageList
    $zh = $list | Where-Object LanguageTag -eq 'zh-Hant-TW'
    if (-not $zh) {
        $list.Add('zh-Hant-TW')
        $zh = $list | Where-Object LanguageTag -eq 'zh-Hant-TW'
    }
    if ($zh.InputMethodTips -notcontains $tipId) {
        $zh.InputMethodTips.Add($tipId)
        Set-WinUserLanguageList $list -Force
    }
    Write-Host '已加入目前使用者的中文（台灣）輸入法清單。按 Win+Space 切換。' -ForegroundColor Green
}
