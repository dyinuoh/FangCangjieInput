# 方倉輸入法

Windows 11 上的 TSF 倉頡輸入法：以倉頡碼取字，再像新注音一樣在組字區選詞、改字、聯想，並從使用者的選擇學習。
授權 GPL-3.0-or-later。設計見 [技術設計](docs/方倉輸入法-技術設計-v0.1.md) 與 [選詞系統設計](docs/design/選詞系統設計-v0.1.md)。

## 目前進度：M2 選詞與聯想

- **組字區**：選好的字先留在組字區（實線底線），可以用方向鍵回去改字，Enter 才送出；
  正在打的碼是虛線，正在改的字是粗線。超過 20 字時，最前面的字自動送出。
- **重碼自動挑字**：組字區裡的字會依詞頻重新挑選，例如打「自」再打 `su` 的首選「己」，會自動變成「自己」。
  手動選過的字不會被改，標點會隔開前後文。
- **簡碼打詞**：以首尾四碼構詞，例如 `llyk` → 中文、`mubw` → 電腦、`onmk` → 今天。
  候選順序是單字全碼、詞碼完全相符的詞，碼長三碼以上時再補最多三個接續的詞。
  詞庫有約 10 萬詞（小麥注音詞頻，MIT）。
- **聯想詞**：送出或選字後，依游標前一、兩個字列出最多 9 個接續字詞，按 Shift+數字選，Esc 或繼續打字就關掉。
- 失去焦點、停用或關閉輸入法時，組字區裡已選的字會送出，打到一半的碼放棄。

M1 已完成的部分：

- 以內建倉頡三代碼表打字：字母鍵輸入（組字區顯示字根，最多五碼）。
- 候選視窗：Direct2D 繪製，跟隨淺色／深色與高對比主題、各螢幕 DPI，出現在游標下方（貼底時翻到上方），
  頁尾顯示反白字的字根與頁碼。支援 UI Automation（AutomationId `IME_Candidate_Window`）與 IME WinEvent，
  也支援 UILess 模式（全螢幕遊戲等自行繪製候選的程式）。
- 萬用字元：`?` 代表一碼、`*` 代表零到多碼（例如 `h?i`、`hq*`）。
- 中英切換、全半形、中文標點、符號表；工作列顯示「中／英」圖示，點一下切換。
- 從使用者選字學習屬於 M3；倉頡五代、詞幹表、簡易／速成與設定畫面也還沒做。

### 按鍵

「打碼中」是正在輸入倉頡碼、候選視窗開著；「組字區有字」是已選的字還沒送出、沒在打碼。

| 按鍵 | 打碼中 | 組字區有字 | 都沒有 |
|---|---|---|---|
| a–z | 輸入倉頡碼 | 在游標處開始打新字 | 開始打碼 |
| `?` `*` | 萬用字元 | 放入中文標點 | 輸出全形標點 |
| 空白 | 把反白的候選放進組字區 | 不動作（全形時放入全形空白） | 放行（全形時輸出全形空白） |
| 1–9 | 選這一頁的第幾個 | 放入數字 | 放行（全形時輸出全形數字） |
| ← → ↑ ↓、Home、End | 移動反白 | ← → Home End 移動游標；↓ 開改字清單 | 放行 |
| `-` `=`、PageUp、PageDown | 翻頁 | 放入標點 | 放行 |
| 其他標點 | 放入反白的字，再放入中文標點（頂字） | 放入中文標點 | 輸出中文標點，例如 `,` → `，`、`[` → `「` |
| `` ` `` | | 開啟符號表 | 開啟符號表 |
| Enter | 把打到一半的碼當英文放入 | 送出整個組字區 | 放行 |
| Backspace | 刪一碼 | 刪游標前的字 | 放行 |
| Delete | | 刪游標後的字 | 放行 |
| Esc | 清掉打到一半的碼 | 清空組字區 | 放行 |
| Shift+1–9（`!@#…`） | | | 聯想詞開著時選第幾個 |
| 單按 Shift | 切到英文，組字區連同打到一半的碼（當英文）一起送出 | 切到英文，送出組字區 | 中英切換 |
| Shift+空白 | 全形／半形切換 | 全形／半形切換 | 全形／半形切換 |

改字清單（↓ 開啟）裡：↑ ↓ ← → 移動反白，空白、Enter 或 1–9 換字，Esc／Backspace 關掉，直接打碼則改打新字。
聯想詞開著時，Esc 關掉清單；其他鍵先關掉清單，再照上表處理。

Ctrl／Alt 組合鍵一律放行。也可以用滑鼠點候選字。

### 選項

還沒有設定畫面，暫時在登錄檔 `HKCU\Software\FangCang` 下建 DWORD 值，程式重新切到方倉後生效：

| 值 | 意義 | 預設 |
|---|---|---|
| `Preedit` | 1 = 組字區；0 = 選字就直接送出（M1 的行為） | 1 |
| `Association` | 1 = 顯示聯想詞；0 = 不顯示 | 1 |
| `WordRule` | 構詞規則：1 = 首尾四碼；2 = RIME 五碼構詞 | 1 |
| `CharFirst` | 1 = 單字全碼排在詞前面；0 = 依頻率混排 | 1 |

## 專案結構

```
core/           Rust 引擎 fangcang-core（詞庫格式、構詞碼、組字區與自動挑字、聯想、C ABI；include/ 為 C 標頭）
tools/dictc/    詞庫編譯工具：碼表與詞表文字檔 → system.fcd；也能查碼、模擬打字（dictc type）
data/           碼表、詞表文字檔與資料授權（LICENSES.md）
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
整合測試在本機 TSF 上直接驅動 DLL（不需註冊、不需系統管理員），檢查組字、候選清單、標點、模式切換、UI Automation 與 UILess 流程。

DLL 與 Rust 引擎都靜態連結 C runtime，不依賴 VC++ 可轉散發套件。

## 在本機試用（需要系統管理員）

```powershell
./installer/dev-install.ps1 -AddToLanguageList
```

把 DLL 複製到 Program Files、註冊，並加入目前使用者的「中文（台灣）」輸入法清單；按 Win+Space 切到「方倉輸入法」。
移除：`./installer/dev-uninstall.ps1`。

### 驗收清單

在下列程式切到方倉，逐項確認：

- 打「hqi 空白 Enter」得到「我」；候選視窗出現在文字游標附近。
- 打「hbu 空白 su 空白」，組字區自動變成「自己」，Enter 送出。
- 打「llyk 空白 Enter」得到「中文」。
- 送出「台」後出現聯想詞，按 Shift+數字選「灣」。
- 組字區有字時按 ← 再按 ↓，可以換掉游標後那個字。
- 單按 Shift 後工作列圖示變成「英」，可直接打英文。

程式：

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
