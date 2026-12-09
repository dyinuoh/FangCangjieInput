# SPDX-License-Identifier: GPL-3.0-or-later
<#
.SYNOPSIS
  編譯安裝程式：build\installer\FangCang-Setup-<版本>.exe 與其 SHA-256 檢核檔。

.DESCRIPTION
  需要先以 ./build.ps1 建出 x64 與 x86 Release，並安裝 Inno Setup 7 以上（ISCC.exe）。
  版本號取自 Cargo.toml 的 [workspace.package] version（與 DLL 的版本資訊相同）。
  本腳本不會安裝或註冊輸入法。

.EXAMPLE
  ./build.ps1
  ./installer/build-installer.ps1
#>
[CmdletBinding()]
param([string]$Iscc)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent

function Find-Iscc {
    # 先找 7 版的固定位置：PATH 上可能是舊的 6 版（例如 GitHub 的 Windows 執行環境內建 6 版），沒有繁體中文語言檔。
    $candidates = @(foreach ($dir in (Join-Path $env:LOCALAPPDATA 'Programs'), ${env:ProgramFiles(x86)}, $env:ProgramFiles) {
        Join-Path $dir 'Inno Setup 7\ISCC.exe'
    })
    $candidates += Join-Path $env:USERPROFILE 'scoop\apps\inno-setup\current\ISCC.exe'
    $cmd = Get-Command ISCC.exe -ErrorAction SilentlyContinue
    if ($cmd) { $candidates += $cmd.Source }
    foreach ($c in $candidates) {
        if (-not (Test-Path $c)) { continue }
        if (Test-Path (Join-Path (Split-Path $c) 'Languages\ChineseTraditional.isl')) { return $c }
        Write-Host "    略過 $c（沒有繁體中文語言檔，需要 Inno Setup 7 以上）"
    }
    throw '找不到 ISCC.exe，請安裝 Inno Setup 7 以上，或以 -Iscc 指定路徑。'
}

$cargo = Get-Content (Join-Path $root 'Cargo.toml') -Raw
if ($cargo -notmatch 'version = "(\d+\.\d+\.\d+)"') { throw '無法從 Cargo.toml 讀出版本號' }
$version = $Matches[1]

foreach ($f in 'build\x64\Release\FangCang.dll', 'build\x64\Release\FangCang.exe', 'build\x86\Release\FangCang.dll', 'build\data\system.fcd') {
    if (-not (Test-Path (Join-Path $root $f))) { throw "找不到 $f，請先執行 ./build.ps1" }
}
$dllVersion = (Get-Item (Join-Path $root 'build\x64\Release\FangCang.dll')).VersionInfo.ProductVersion
if ($dllVersion -ne $version) { throw "DLL 版本 $dllVersion 與 Cargo.toml 的 $version 不同，請重新執行 ./build.ps1" }

if (-not $Iscc) { $Iscc = Find-Iscc }
Write-Host "==> 編譯安裝程式 $version（$Iscc）" -ForegroundColor Cyan
& $Iscc /Q "/DAppVersion=$version" (Join-Path $PSScriptRoot 'FangCang.iss')
if ($LASTEXITCODE -ne 0) { throw "ISCC 失敗（結束代碼 $LASTEXITCODE）" }

$setup = Join-Path $root "build\installer\FangCang-Setup-$version.exe"
$hash = (Get-FileHash $setup -Algorithm SHA256).Hash.ToLowerInvariant()
# 與 sha256sum 相同的格式，可用 `sha256sum -c` 或 Get-FileHash 核對。
"$hash  $(Split-Path $setup -Leaf)" | Set-Content -Encoding ascii "$setup.sha256"
Write-Host "完成：$setup" -ForegroundColor Green
Write-Host "SHA-256：$hash"
