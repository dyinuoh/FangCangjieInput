# 詞庫資料來源與授權

方倉輸入法以 GPL-3.0-or-later 發佈。本資料夾的碼表與詞頻來自下列開放資料，皆與 GPL-3.0 相容。
散布時（含安裝程式與 About 畫面）須一併附上本檔與 `licenses/` 內的授權文字。

| 檔案 | 來源 | 授權 | 用途 |
| --- | --- | --- | --- |
| `cangjie3.tsv` 的碼與字 | [ibus-table-chinese](https://github.com/mike-fabian/ibus-table-chinese) `tables/cangjie/cangjie3.txt`（main 分支，commit `c7fcdcb8`，SHA-256 `a42088dd…c46f9a79`）；原出 chinesecj.com（倉頡之友‧馬來西亞），作者 Roy Hiu-yeung Chan | 檔頭聲明「Freely redistributable without restriction」；原檔頭見 `licenses/cangjie3-ibus-header.txt` | 倉頡三代單字碼表 |
| `cangjie3.tsv` 的頻率欄 | [小麥注音 McBopomofo](https://github.com/openvanilla/McBopomofo) `Source/Data/phrase.occ`（master，commit `34fad820`，SHA-256 `a5854286…16fd3f47`） | MIT，全文見 `licenses/McBopomofo-MIT.txt` | 單字頻率，決定重碼首選 |
| `words.tsv` | 同上，小麥注音 `phrase.occ` 的多字詞 | MIT，同上 | 詞與詞頻：構詞碼表（由各字倉頡碼算出）、自動挑字的詞頻、聯想詞 |

## 產生方式

```powershell
cargo run --release -p dictc -- import-ibus cangjie3.txt --freq phrase.occ -o data/cangjie3.tsv
cargo run --release -p dictc -- import-words --freq phrase.occ -o data/words.tsv
```

`words.tsv`：

- 只取兩字以上、全為漢字、次數大於 0 的詞，依次數由高到低，共 102,149 詞。
- 詞碼不存在檔案裡，編譯 system.fcd 時才由 `cangjie3.tsv` 的字碼依兩種構詞規則算出（見 `core/src/wordcode.rs`）。
  詞中有字查不到倉頡碼時，那個詞只收進詞頻表（聯想、挑字用），不收進詞碼表。

- 只取碼為 a–z 的條目（17,578 行）；ibus 表中的標點符號條目不收（標點選單屬於 M1）。
- 頻率為該字在 phrase.occ 中的單字次數；查不到的字（多為罕用字與簡化字）為 0，排在同碼的有頻率字之後。
- 同碼同字的重複條目在編譯 system.fcd 時合併，實際收錄 17,570 筆。

## 程式使用的第三方元件

方倉助手 `FangCang.exe` 靜態連結下列元件（輸入法 DLL 不含這些元件）：

| 元件 | 版本 | 授權 | 用途 |
| --- | --- | --- | --- |
| [SQLite](https://sqlite.org/)（經 libsqlite3-sys 的 `bundled` 編入） | libsqlite3-sys 0.35 | 公有領域 | 使用者資料庫 `user.db` |
| [rusqlite](https://github.com/rusqlite/rusqlite) | 0.37 | MIT | SQLite 的 Rust 介面 |
| [windows-sys](https://github.com/microsoft/windows-rs) | 0.61 | MIT 或 Apache-2.0 | Win32 API 宣告 |

以上授權皆與 GPL-3.0 相容；發佈安裝程式時一併附上各自的授權文字（M4 安裝程式處理）。

## 之後要加入的資料（見 docs/design/選詞系統設計-v0.1.md）

- 倉頡五代碼表：rime-cangjie（資料檔標 GPL、repo 為 LGPL-3.0），加入前核對並記錄於此。
- 倉頡五代詞幹表 cangjie5.stem：同上。
