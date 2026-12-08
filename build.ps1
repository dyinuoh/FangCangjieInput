# SPDX-License-Identifier: GPL-3.0-or-later
<#
.SYNOPSIS
  建置方倉輸入法：Rust 引擎與測試、系統詞庫、TSF DLL 與其整合測試。

.EXAMPLE
  ./build.ps1                       # x64 與 x86 Release，含全部測試
  ./build.ps1 -Platforms x64 -Configuration Debug
  ./build.ps1 -Platforms ARM64 -SkipTests   # 需安裝 VS 的「MSVC ARM64 建置工具」

輸出：build\<x64|x86|ARM64>\<Configuration>\FangCang.dll 與 data\system.fcd。
本腳本不會註冊或安裝輸入法；那是 installer\dev-install.ps1 的工作。
#>
[CmdletBinding()]
param(
    [ValidateSet('x64', 'x86', 'ARM64')]
    [string[]]$Platforms = @('x64', 'x86'),
    [ValidateSet('Release', 'Debug')]
    [string]$Configuration = 'Release',
    [switch]$SkipTests
)

$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot

function Invoke-Step([string]$title, [scriptblock]$block) {
    Write-Host "==> $title" -ForegroundColor Cyan
    & $block
    if ($LASTEXITCODE -ne 0) { throw "$title 失敗（結束代碼 $LASTEXITCODE）" }
}

function Find-MSBuild {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (-not (Test-Path $vswhere)) { throw '找不到 vswhere.exe，請安裝 Visual Studio 或 Build Tools（含「使用 C++ 的桌面開發」）。' }
    $msbuild = & $vswhere -latest -products * -requires Microsoft.Component.MSBuild -find 'MSBuild\**\Bin\MSBuild.exe' | Select-Object -First 1
    if (-not $msbuild) { throw '找不到 MSBuild.exe。' }
    return $msbuild
}

Push-Location $root
try {
    if (-not $SkipTests) {
        Invoke-Step 'Rust 單元測試' { cargo test --workspace --quiet }
    }

    Invoke-Step '編譯系統詞庫 system.fcd' {
        cargo build --release --quiet -p dictc
        if ($LASTEXITCODE -ne 0) { return }
        New-Item -ItemType Directory -Force (Join-Path $root 'build\data') | Out-Null
        & (Join-Path $root 'target\release\dictc.exe') build --cangjie3 data\cangjie3.tsv --words data\words.tsv -o build\data\system.fcd
    }

    $msbuild = Find-MSBuild
    foreach ($p in $Platforms) {
        $msPlatform = if ($p -eq 'x86') { 'Win32' } else { $p }
        Invoke-Step "建置 TSF DLL（$p $Configuration）" {
            & $msbuild tip\FangCang.Tip.vcxproj -nologo -v:minimal -m "-p:Configuration=$Configuration" "-p:Platform=$msPlatform"
        }
        if ($SkipTests) { continue }

        $hostArch = $env:PROCESSOR_ARCHITECTURE
        if ($p -eq 'ARM64' -and $hostArch -ne 'ARM64') {
            Write-Host "    （略過 ARM64 整合測試：本機不是 ARM64）"
            continue
        }
        Invoke-Step "建置整合測試（$p）" {
            & $msbuild tip\FangCang.Tests.vcxproj -nologo -v:minimal "-p:Configuration=$Configuration" "-p:Platform=$msPlatform"
        }
        Invoke-Step "執行整合測試（$p）" {
            & (Join-Path $root "build\$p\$Configuration\FangCangTipTest.exe")
        }
    }
    Write-Host "完成。輸出在 build\<平台>\$Configuration\" -ForegroundColor Green
}
finally {
    Pop-Location
}
