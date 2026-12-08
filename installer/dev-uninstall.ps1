# SPDX-License-Identifier: GPL-3.0-or-later
#Requires -RunAsAdministrator
<#
.SYNOPSIS
  移除 dev-install.ps1 安裝的方倉輸入法：從使用者輸入法清單移除、取消註冊、刪除檔案。

.DESCRIPTION
  DLL 若仍被程式載入，會改名並在重新開機後再刪（-KeepFiles 則完全不刪檔）。
  不會動到 %LOCALAPPDATA%\FangCang（使用者資料）。
#>
[CmdletBinding()]
param([switch]$KeepFiles)

$ErrorActionPreference = 'Stop'
$tipId = '0404:{12EAA442-CE24-4757-8E2A-37F5AAAD9481}{9B13E31A-A13E-4D9D-8579-BC5A2F69568F}'

$list = Get-WinUserLanguageList
$changed = $false
foreach ($lang in $list) {
    if ($lang.InputMethodTips -contains $tipId) {
        [void]$lang.InputMethodTips.Remove($tipId)
        $changed = $true
    }
}
if ($changed) {
    Set-WinUserLanguageList $list -Force
    Write-Host '已從輸入法清單移除。'
}

$targets = @(
    @{ Dir = Join-Path $env:ProgramFiles 'FangCang'; RegSvr = Join-Path $env:windir 'System32\regsvr32.exe' },
    @{ Dir = Join-Path ${env:ProgramFiles(x86)} 'FangCang'; RegSvr = Join-Path $env:windir 'SysWOW64\regsvr32.exe' }
)

Add-Type -Namespace FangCang -Name Native -MemberDefinition @'
[DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
public static extern bool MoveFileEx(string existing, string newName, int flags);
'@
$MOVEFILE_DELAY_UNTIL_REBOOT = 4

# 方倉助手：結束執行、取消開機啟動（使用者資料 %LOCALAPPDATA%\FangCang 保留）。
Get-Process FangCang -ErrorAction SilentlyContinue | Stop-Process -Force
Remove-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name FangCang -ErrorAction SilentlyContinue

foreach ($t in $targets) {
    $dll = Join-Path $t.Dir 'FangCang.dll'
    if (Test-Path $dll) {
        Start-Process $t.RegSvr -ArgumentList '/u', '/s', "`"$dll`"" -Wait | Out-Null
        Write-Host "已取消註冊：$dll"
    }
    if ($KeepFiles -or -not (Test-Path $t.Dir)) { continue }
    foreach ($f in Get-ChildItem $t.Dir -Recurse -File) {
        try {
            Remove-Item $f.FullName -Force
        } catch {
            [void][FangCang.Native]::MoveFileEx($f.FullName, $null, $MOVEFILE_DELAY_UNTIL_REBOOT)
            Write-Host "  使用中，重新開機後刪除：$($f.FullName)"
        }
    }
    Remove-Item $t.Dir -Recurse -Force -ErrorAction SilentlyContinue
}
Write-Host '完成。' -ForegroundColor Green
