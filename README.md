# 方倉輸入法

Windows 11 上的 TSF 倉頡輸入法：以倉頡碼取字，再像新注音一樣在組字區選詞、改字、聯想，並從使用者的選擇學習。
授權 GPL-3.0-or-later。設計見 [技術設計](docs/方倉輸入法-技術設計-v0.1.md) 與 [選詞系統設計](docs/design/選詞系統設計-v0.1.md)。

## 目前進度：M0 骨架

- 文字服務 DLL 可註冊、出現在輸入法清單。
- 以內建倉頡三代碼表打單字：字母鍵輸入（組字區顯示字根，最多五碼），空白鍵送出首選字。
- Backspace 刪一碼、Esc 清空、Enter 把打到一半的碼當英文送出；Ctrl／Alt 組合鍵照常運作。
- 沒有候選視窗，重碼字只能打出首選（例如 su 永遠是「已」）。候選視窗、重碼選字、中英切換、標點屬於 M1。

## 專案結構

```
core/           Rust 引擎 fangcang-core（碼表查詢、組字狀態、C ABI；include/ 為 C 標頭）
tools/dictc/    詞庫編譯工具：碼表文字檔 → system.fcd
data/           碼表文字檔與資料授權（LICENSES.md）
tip/            C++ TSF 文字服務 DLL（FangCang.Tip.vcxproj）與整合測試（FangCang.Tests.vcxproj）
installer/      開發用安裝、移除、學習記錄原型驗證腳本
build.ps1       一鍵建置與測試
```

## 建置

需要：

- Visual Studio 2022 以上或 Build Tools，含「使用 C++ 的桌面開發」與 Windows 11 SDK。
  建 ARM64 版另需「MSVC ARM64 建置工具」元件。
- Rust（rustup），並加入 target：`rustup target add i686-pc-windows-msvc aarch64-pc-windows-msvc`

```powershell
./build.ps1
```

會依序執行 Rust 單元測試、編出 `build\data\system.fcd`、建置 x64 與 x86 的 `FangCang.dll`，並執行整合測試。
整合測試在本機 TSF 上直接驅動 DLL（不需註冊、不需系統管理員），檢查組字與送出的文字；執行時請關閉 Caps Lock。

DLL 與 Rust 引擎都靜態連結 C runtime，不依賴 VC++ 可轉散發套件。

## 在本機試用（需要系統管理員）

```powershell
./installer/dev-install.ps1 -AddToLanguageList
```

把 DLL 複製到 Program Files、註冊，並加入目前使用者的「中文（台灣）」輸入法清單；按 Win+Space 切到「方倉輸入法」。
移除：`./installer/dev-uninstall.ps1`。

### M0 驗收清單

在下列程式切到方倉，打「hqi 空白」應得「我」，「amyo 空白」應得「是」：

- [ ] 記事本
- [ ] Edge（網址列與網頁輸入框）
- [ ] Word
- [ ] Windows Terminal
- [ ] 一個 WinUI／商店程式（例如「計算機」或「設定」的搜尋框）

商店程式內寫入學習記錄的原型驗證（不需系統管理員）：

```powershell
./installer/dev-probe-userdata.ps1 -Setup    # 建立 %LOCALAPPDATA%\FangCang\journal 並設定 ACL
# 在上面各程式切到方倉打幾個字
./installer/dev-probe-userdata.ps1 -Report   # 看哪些程式寫入成功
./installer/dev-probe-userdata.ps1 -Remove
```

除錯訊息以 `OutputDebugString` 輸出（前綴 `[FangCang]`），可用 Sysinternals DebugView 檢視；不記錄任何打字內容。
