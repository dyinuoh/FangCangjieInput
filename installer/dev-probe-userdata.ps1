# SPDX-License-Identifier: GPL-3.0-or-later
<#
.SYNOPSIS
  M0 原型驗證：商店程式（AppContainer）內的輸入法能否寫入使用者資料夾。不需要系統管理員權限。

.DESCRIPTION
  -Setup：建立 %LOCALAPPDATA%\FangCang\journal，並授權 ALL APPLICATION PACKAGES（S-1-15-2-1）讀寫。
          資料夾存在時，FangCang.dll 每次在某個程式啟用都會寫一行到 journal\probe-<pid>.log
          （時間、pid、程式檔名、是否 AppContainer；不含任何打字內容）。
  -Report：列出每個程式是否寫入成功。在記事本、Edge、Word、Windows Terminal、一個 WinUI
           商店程式（例如「計算機」或「設定」的搜尋框）各切到方倉打幾個字之後執行。
  -Remove：刪除 journal 資料夾，停止記錄。

.EXAMPLE
  ./installer/dev-probe-userdata.ps1 -Setup
  ./installer/dev-probe-userdata.ps1 -Report
#>
[CmdletBinding(DefaultParameterSetName = 'Report')]
param(
    [Parameter(ParameterSetName = 'Setup')][switch]$Setup,
    [Parameter(ParameterSetName = 'Report')][switch]$Report,
    [Parameter(ParameterSetName = 'Remove')][switch]$Remove
)

$ErrorActionPreference = 'Stop'
$base = Join-Path $env:LOCALAPPDATA 'FangCang'
$journal = Join-Path $base 'journal'

switch ($PSCmdlet.ParameterSetName) {
    'Setup' {
        New-Item -ItemType Directory -Force $journal | Out-Null
        # (OI)(CI)M：子資料夾與檔案繼承「修改」權限。
        icacls $base /grant '*S-1-15-2-1:(OI)(CI)M' | Out-Null
        if ($LASTEXITCODE -ne 0) { throw 'icacls 設定失敗' }
        Write-Host "已建立 $journal 並授權 ALL APPLICATION PACKAGES 讀寫。" -ForegroundColor Green
    }
    'Remove' {
        if (Test-Path $journal) { Remove-Item $journal -Recurse -Force }
        Write-Host '已移除 journal 資料夾。'
    }
    'Report' {
        if (-not (Test-Path $journal)) { Write-Host '尚未 -Setup。'; return }
        $rows = foreach ($f in Get-ChildItem $journal -Filter 'probe-*.log') {
            foreach ($line in Get-Content $f.FullName -Encoding UTF8) {
                $c = $line -split "`t"
                if ($c.Count -ge 5) {
                    [pscustomobject]@{ 時間 = $c[0]; PID = $c[1]; 程式 = $c[2]; AppContainer = ($c[3] -eq '1') }
                }
            }
        }
        if (-not $rows) { Write-Host '沒有任何記錄。'; return }
        $rows | Sort-Object 程式, 時間 | Group-Object 程式 | ForEach-Object {
            $last = $_.Group | Select-Object -Last 1
            [pscustomobject]@{ 程式 = $_.Name; 次數 = $_.Count; AppContainer = $last.AppContainer; 最後 = $last.時間 }
        } | Format-Table -AutoSize
        Write-Host '有出現在清單裡的程式＝該程式內的方倉可以寫入學習記錄。'
        Write-Host '若切到方倉打過字的 AppContainer 程式沒出現，代表寫入被擋，可用 DebugView 看 [FangCang] 錯誤碼。'
    }
}
