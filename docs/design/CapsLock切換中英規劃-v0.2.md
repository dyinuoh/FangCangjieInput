# 方倉輸入法：Caps Lock 切換中英 規劃 v0.2

2026-12-10 · 狀態：規劃定案，待實作。v0.2 依 Frank 12-10 的回覆修訂：切換鍵只有 Shift／Caps Lock 兩種、預設 Shift；不做長按；接受指示燈短暫閃一下（見文末「決定紀錄」）。

## 目標

中英切換除了現在的「單按 Shift」，可以改用 **Caps Lock**。主要用途是玩遊戲：遊戲常用 Shift（衝刺、蹲下、多選），單按 Shift 會誤切成英文或中文。

- 設定頁新增「中英切換鍵」：**Shift（預設）／Caps Lock** 二選一。選 Caps Lock 時，單按 Shift 不再切換。
- 選 Caps Lock 時，按一下 Caps Lock＝切換中英，**大寫鎖定不會跟著打開**。
- 仍然要能打大寫：**Shift＋Caps Lock** 才是原本的大寫鎖定。

**不做**（第一版）：Shift 與 Caps Lock 同時可切換；長按 Caps Lock 當大寫鎖定；自訂任意切換鍵；日文鍵盤的 Caps Lock（英數鍵）；讓 Caps Lock 指示燈代表「英」。

## 現況（看過程式碼）

- `TextService.cpp`：單按 Shift 由 `shiftAlone_` 判斷，放開 Shift 時呼叫 `ToggleChinese()`；中間按過其他鍵或 Ctrl／Alt 就不切換。所以遊戲中「按住 Shift＋W」不會切，但**單點 Shift 會切**，這就是遊戲裡的問題。
- `CoreEngine.cpp`：`VK_CAPITAL` 目前直接放行；Caps Lock 開著時，中文模式下字母變大寫、不組字，等於「臨時打英文大寫」。這個行為要保留給 Shift＋Caps Lock 打開的真正大寫鎖定。
- `engine.rs` 的 `set_mode()`：切到英文時，組字區已選好的字送出，打到一半的碼當英文字母送出。Caps Lock 切換沿用同一個函式，行為和 Shift 一致。

## 要解決的問題與做法

### 1. 大寫鎖定會跟著切換（最主要的問題）

Windows 在按鍵送到程式（和輸入法）**之前**就已經切換了大寫狀態與指示燈。輸入法在 `OnKeyDown` 裡把 Caps Lock「吃掉」，大寫狀態還是已經變了。三種做法：

| 做法 | 說明 | 優點 | 缺點 |
| --- | --- | --- | --- |
| **A. 事後補按一次（建議）** | 輸入法收到 Caps Lock 後切換中英，再用 `SendInput` 補送一次 Caps Lock，把大寫狀態切回原樣；補送的鍵帶自訂標記（`dwExtraInfo`），輸入法看到就略過 | 在目標程式自己的行程裡執行，**以系統管理員身分執行的程式也有效**；不必常駐攔截 | 指示燈會閃一下；開了「切換鍵音效」會響兩聲 |
| B. 全域底層攔截 | 方倉助手用 `WH_KEYBOARD_LL` 在系統切換大寫前攔下 Caps Lock | 指示燈不閃 | 以系統管理員身分執行的程式收不到（除非簽章＋UIAccess，我們不付費簽章）；**防作弊軟體可能把全域鍵盤攔截當成外掛**；攔截回應太慢會被系統移除 |
| C. 不擋，把大寫燈當「英」燈 | 大寫開＝英文，輸入法把英文字母改成小寫送出 | 指示燈有意義 | 英文模式下所有字母都要由輸入法代送，終端機、遊戲、快捷鍵相容性差 |

採用 **A**（Frank 12-10 決定，接受指示燈閃一下）。B 的防作弊風險正好打中「玩遊戲」這個主要用途。

### 2. 還是要能打大寫

- **Shift＋Caps Lock**：放行，照系統原本的大寫鎖定，中英模式不變。
- 不做長按（Frank 12-10 決定）。按住 Caps Lock 不放也只算短按一次。
- 大寫鎖定開著時，中文模式維持現在的行為：字母打出英文大寫、不組字。

### 3. 「按 Shift 鍵解除大寫」的系統設定

Windows 有個設定「關閉 Caps Lock：按 Shift 鍵」（進階鍵盤設定→輸入語言快速鍵→按鍵設定）。開了這個設定，再按一次 Caps Lock **不會關掉大寫**，做法 A 的補按就失效，大寫會卡在開著。

- 處理：啟動時讀 `HKCU\Keyboard Layout\Attributes`（Shift 解除大寫的旗標）；若開著，補按改送一次 Shift，或在設定頁提示這個設定與 Caps Lock 切換不相容。需實測。

### 4. 攔截不到的情況

- 遊戲若停用輸入法（全螢幕、Raw Input 或直接讀掃描碼），輸入法根本收不到按鍵，Caps Lock 照系統原樣作用。這時本來就沒有中英問題，可接受。
- 商店程式（AppContainer）：輸入法照樣收得到按鍵；設定值已經授權商店程式讀取，沿用即可。
- 以系統管理員身分執行的程式：做法 A 在同一行程補送，預期可行，需實測。
- 遠端桌面：本機和遠端的大寫狀態會同步，補按可能造成兩邊不一致或來回切。需實測；必要時在遠端桌面視窗裡停用 Caps Lock 切換。

### 5. 組字中途按 Caps Lock

和現在單按 Shift 一樣：切到英文時，已選好的字送出，打到一半的倉頡碼當英文字母送出（例如打了「日月」的碼 `ab` 就送出 `ab`）。不另外設計，保持一致。

### 6. 長按、連打與自動重複

- 按住 Caps Lock 會產生多次按下（自動重複），只認第一次按下，放開時才算完成一次。
- 按 Caps Lock 期間按了其他鍵（例如 Caps Lock＋A），就不切換，跟 Shift 的 `shiftAlone_` 同樣規則。
- 快速連按兩下：各算一次，結果回到原模式。

### 7. 跟其他工具衝突

- PowerToys、AutoHotkey 等把 Caps Lock 改成別的鍵（例如 Ctrl、Esc）：輸入法收到的就不是 Caps Lock，自然不會切換，不衝突。設定頁說明即可。
- 有些遊戲本身用 Caps Lock（走路／跑步切換、語音）：這類遊戲建議切換鍵留在 Shift，或在遊戲裡關掉輸入法。設定頁要讓使用者自己選。
- 系統的輸入法快速鍵（Ctrl＋空白、Alt＋Shift、Win＋空白）不受影響。

## 設定

方倉助手設定頁「按鍵」區新增：

| 機碼值 | 預設 | 選項 |
| --- | --- | --- |
| `ToggleKey` | 0 | 0＝Shift；1＝Caps Lock |

右鍵選單的「中文」項目快捷鍵文字依設定顯示 `Shift` 或 `Caps Lock`。切換時照舊播報「中文／英文」（發音功能開著時）。

## 實作位置

- `tip/src/TextService.cpp`：`OnTestKeyDown／OnKeyDown／OnTestKeyUp／OnKeyUp` 加 `VK_CAPITAL` 處理（`capsAlone_`，同 `shiftAlone_` 規則），放開時切換並補送；略過帶標記的補送鍵。`ToggleKey` 為 1 時 Shift 不再設 `shiftAlone_`。
- `tip/src/CoreEngine.cpp`：讀 `ToggleKey`；`VK_CAPITAL` 維持不交給引擎。
- `helper/src/settings.rs`、`ui.rs`：兩個新選項與說明文字。
- 引擎（Rust）不需改動，沿用 `set_mode()`。
- `tip/tests/TipTest.cpp`：新增測試。

## 測試案例

1. 切換鍵＝Caps Lock：短按 → 中英切換，大寫狀態不變；Shift 單按 → 不切換。
2. Shift＋Caps Lock → 大寫鎖定開，中英不變；中文模式下打字母出大寫英文。
3. Caps Lock＋A（按住時按其他鍵）→ 不切換。
4. 組字區有「日」和碼 `ab` 時按 Caps Lock → 送出「日ab」，模式變英文。
5. 按住 Caps Lock 不放（自動重複）→ 只切換一次。
6. 「按 Shift 鍵解除大寫」設定開著時的行為。
7. 實機：記事本、Word、Edge、商店程式、以系統管理員身分執行的程式、遠端桌面、兩三款常見遊戲（含有防作弊的）。

## 里程碑

- C1：設定值與 Shift 停用（最簡單，先解決遊戲誤切）。
- C2：Caps Lock 短按切換＋補按還原＋Shift＋Caps Lock 大寫鎖定。
- C3：「按 Shift 鍵解除大寫」設定的處理、實機測試。

## 決定紀錄

- 12-10 Frank：切換鍵選項為 Shift／Caps Lock，預設維持 Shift。
- 12-10 Frank：Shift＋Caps Lock → 大寫鎖定開，中英不變；中文模式下打字母出大寫英文。不做長按。
- 12-10 Frank：指示燈短暫閃一下（做法 A）可以接受。

## 參考

- [LowLevelKeyboardProc（Microsoft Learn）](https://learn.microsoft.com/en-us/windows/win32/winmsg/lowlevelkeyboardproc)
- [kanata #831：底層鍵盤攔截在系統管理員程式中無效，需要 UIAccess](https://www.github.com/jtroo/kanata/issues/831)
- [User Interface Privilege Isolation（Wikipedia）](https://en.wikipedia.org/wiki/User_Interface_Privilege_Isolation)
