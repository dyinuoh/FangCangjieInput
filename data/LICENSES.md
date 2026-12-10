# 詞庫資料來源與授權

方倉輸入法以 GPL-3.0-or-later 發佈。本資料夾的碼表與詞頻來自下列開放資料，皆與 GPL-3.0 相容。
散布時（含安裝程式與 About 畫面）須一併附上本檔與 `licenses/` 內的授權文字。

| 檔案 | 來源 | 授權 | 用途 |
| --- | --- | --- | --- |
| `cangjie3.tsv` 的碼與字 | [ibus-table-chinese](https://github.com/mike-fabian/ibus-table-chinese) `tables/cangjie/cangjie3.txt`（main 分支，commit `c7fcdcb8`，SHA-256 `a42088dd…c46f9a79`）；原出 chinesecj.com（倉頡之友‧馬來西亞），作者 Roy Hiu-yeung Chan | 檔頭聲明「Freely redistributable without restriction」；原檔頭見 `licenses/cangjie3-ibus-header.txt` | 倉頡三代單字碼表 |
| `cangjie3.tsv` 的頻率欄 | [小麥注音 McBopomofo](https://github.com/openvanilla/McBopomofo) `Source/Data/phrase.occ`（master，commit `34fad820`，SHA-256 `a5854286…16fd3f47`） | MIT，全文見 `licenses/McBopomofo-MIT.txt` | 單字頻率，決定重碼首選 |
| `words.tsv` | 同上，小麥注音 `phrase.occ` 的多字詞 | MIT，同上 | 詞與詞頻：構詞碼表（由各字倉頡碼算出）、自動挑字的詞頻、聯想詞 |
| `cangjie5.tsv` 的碼與字 | [rime-cangjie](https://github.com/rime/rime-cangjie) `cangjie5.base.dict.yaml`（commit `fcb3d7dd`，SHA-256 `0b7a8017…97772799`）；單字碼表《五倉世紀》原出 chinesecj.com | 檔頭標「License: GPL」；repo 的 LICENSE 為 LGPL-3.0（全文見 `licenses/rime-cangjie-LGPL-3.0.txt`），原檔頭見 `licenses/cangjie5-rime-header.txt` | 倉頡五代單字碼表 |
| `cangjie5.tsv` 的頻率欄 | 小麥注音 `phrase.occ`，同上 | MIT，同上 | 單字頻率 |
| `cangjie5-stem.tsv` | rime-cangjie `cangjie5.stem.dict.yaml`（commit `fcb3d7dd`，SHA-256 `a1520835…bbd49b8a`）；惜緣製作、佛振修訂的倉頡五代構詞碼表 | 同上 | 構詞碼表：算詞碼時取代單字碼 |
| `idioms.tsv` | 中華民國教育部（Ministry of Education, R.O.C.）。《成語典》（版本編號：2020_20260929）網址：https://dict.idioms.moe.edu.tw/ 。由[國語辭典公眾授權網](https://language.moe.gov.tw/001/Upload/Files/site_content/M0001/respub/dict_idiomsdict_download.html)下載的文字資料庫 `dict_idioms_2020_20260929.zip`（SHA-256 `33dc230c…ad2850e`） | 創用CC 姓名標示-禁止改作 臺灣 3.0 版（https://creativecommons.org/licenses/by-nd/3.0/tw/legalcode ），並依《成語典》使用說明（全文見 `licenses/moe-idioms-usage.pdf`，散布時須完整附上）。只取「成語」欄的詞目，一字未改，未轉簡化字，不含釋義等其他內容 | 成語快打：成語表與字索引；全為漢字的成語也併入詞表 |
| `t2s.tsv` | [OpenCC](https://github.com/BYVoid/OpenCC)（開放中文轉換，作者 Carbo Kuo 與貢獻者）正式版 ver.1.4.2（commit `025f371d`）的字典 `data/dictionary/`：`TSCharacters.txt`（SHA-256 `737c21c6…f1e5d925`）、`TSPhrases.txt`（`362fa1b9…7c06cb1f`）、`TWVariants.txt`（`e187278e…9e95a6a5`）、`TWVariantsRevPhrases.txt`（`5ebfb4bd…cd371256`）、`TWPhrasesRev.txt`（`2c139693…1caaf4bd`） | Apache-2.0，全文見 `licenses/OpenCC-Apache-2.0.txt`。方倉的修改：改成 `層級<Tab>繁<Tab>簡` 格式（`dictc import-opencc`），每個鍵只取第一個值，`TWVariants` 反向使用，簡體在 BMP 以外的單字與繁簡相同的單字不收 | 打繁出簡：繁→簡轉換表；編譯時另由它與字頻算出簡體專用字表（手動加詞檢查用） |
| `cangjie-extra.tsv` | 方倉專案自編：Frank 指定的罕用字倉頡碼（目前 2 字：㝱、𠟃，為《成語典》用字） | 與本專案同為 GPL-3.0-or-later | 補充三代與五代碼表沒收的字（`dictc build --extra`） |
| `zhuyin.tsv` | 小麥注音 `Source/Data/BPMFBase.txt`（commit `34fad820`，SHA-256 `0acea111…ccae29bd`）、`heterophony1.list`／`2`／`3`（`dd56ab4c…6942fcd5`、`164e7ed7…bb852a53`、`8be3f37f…68a32cd9`）、`BPMFMappings.txt`（`0972cc95…a7801a78`），加上 `phrase.occ` 的詞頻 | MIT，同上 | 打字發音的「唸注音」：每字的讀音與常用程度 |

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

## 打繁出簡轉換表的產生方式

```powershell
# 從 OpenCC ver.1.4.2 的 data/dictionary 取上列五個檔案放進 data/opencc/（不放進版本庫）
cargo run --release -p dictc -- import-opencc data/opencc -o data/t2s.tsv
```

- 層級 `v`（台灣字形→標準字形）1,167 筆、`p`（台灣用詞→大陸用詞）810 筆、`s`（繁→簡）3,509 筆。
- 簡體在 BMP 以外的 219 個單字（例如「勣→𪟝」）不收，打繁出簡時保留繁體。
- 檢查轉換結果：`dictc t2s build\data\system.fcd "頭髮很乾" [--tw 1]`。

## 程式使用的第三方元件

方倉助手 `FangCang.exe` 靜態連結下列元件（輸入法 DLL 不含這些元件）：

| 元件 | 版本 | 授權 | 用途 |
| --- | --- | --- | --- |
| [SQLite](https://sqlite.org/)（經 libsqlite3-sys 的 `bundled` 編入） | libsqlite3-sys 0.35 | 公有領域 | 使用者資料庫 `user.db` |
| [rusqlite](https://github.com/rusqlite/rusqlite) | 0.37 | MIT | SQLite 的 Rust 介面 |
| [windows-sys](https://github.com/microsoft/windows-rs) | 0.61 | MIT 或 Apache-2.0 | Win32 API 宣告 |
| [windows](https://github.com/microsoft/windows-rs)、windows-core | 0.62 | MIT 或 Apache-2.0 | WinRT 語音合成（打字發音）；Direct2D／DirectWrite（符號面板） |

以上授權皆與 GPL-3.0 相容；發佈安裝程式時一併附上各自的授權文字（M4 安裝程式處理）。

## 倉頡五代與構詞碼表的產生方式

```powershell
cargo run --release -p dictc -- import-rime cangjie5.base.dict.yaml --freq phrase.occ -o data/cangjie5.tsv
cargo run --release -p dictc -- import-rime-stem cangjie5.stem.dict.yaml -o data/cangjie5-stem.tsv
```

- `cangjie5.tsv`：23,936 筆（含 x 開頭的難字碼），其中 8,278 筆有頻率。
- `cangjie5-stem.tsv`：855 字中收 854 字；「夙」的構詞碼 `hn'mn'i` 超過詞庫碼欄的 6 碼上限，未收（算詞碼時改用單字碼）。
- 構詞碼表依五代碼編成；三代碼表只對三代碼與五代碼相同的字套用（607 字）。
- rime-cangjie 的 `cangjie5.extended`（擴充字）未收。
- 原始 yaml 不放進版本庫（`.gitignore` 的 `data/rime-cangjie/`），需要重新產生時從上列 commit 下載。

## 成語表的產生方式

```powershell
python tools/idioms/import_idioms.py dict_idioms_2020_20260929.xlsx -o data/idioms.tsv
```

- 從 zip 解出的 xlsx 只讀「編號」「成語」「主條成語／非主條成語」三欄，共 5,489 條（主條 1,664）。只用 Python 標準函式庫。
- 原始 zip 不放進版本庫，需要重新產生時從上列網址下載並核對 SHA-256。
- `dictc build --idioms` 編成成語表（system.fcd 第 37 號表）與字索引（第 38 號表）；全為漢字、原本不在詞表的 3,939 個成語以頻率 1 併入詞表。
- 成語用到而碼表沒有的字（㝱、𠟃）由 `cangjie-extra.tsv` 補碼。

## 注音表的產生方式

```powershell
cargo run --release -p dictc -- import-zhuyin BPMFBase.txt --h1 heterophony1.list --h2 heterophony2.list --h3 heterophony3.list --mappings BPMFMappings.txt --freq phrase.occ -o data/zhuyin.tsv
```

- 26,492 筆讀音、21,744 字。常用程度 = 多音字排序（heterophony 檔的先後）為主，再以含該讀音的詞在 phrase.occ 中的次數為輔。
- 唸注音時每字最多唸三個讀音，依常用程度排序。
- 原始檔不放進版本庫（`.gitignore` 的 `data/mcbopomofo/`），需要重新產生時從上列 commit 下載。

## 符號表資料

`symbols.tsv` 由 `dictc import-symbols` 從下列資料產生，原始檔不放進版本庫（`.gitignore` 的 `data/unicode/`、`data/cldr/`）。

| 來源 | 檔案（SHA-256 前後 8 碼） | 授權 | 用途 |
| --- | --- | --- | --- |
| [Unicode 18.0.0](https://www.unicode.org/Public/18.0.0/) 字元資料庫 | `ucd/UnicodeData.txt`（`0736451d…9ea08950`）、`ucd/Blocks.txt`（`a58f8d32…aabfd553`）、`ucd/DerivedAge.txt`（`58b04334…74f8dbac`） | Unicode License v3，全文見 `licenses/Unicode-3.0.txt` | 字元類別、區塊、英文名稱、相容分解（推出「圓圈1」「全形逗號」等中文名稱） |
| Unicode Emoji 18.0 | `emoji/emoji-test.txt`（`8f3735cd…c57ab21a`） | 同上 | emoji 分組與排序、完整限定序列、膚色與方向變體 |
| [CLDR 49](https://github.com/unicode-org/cldr/tree/release-49) | `common/annotations/zh_Hant.xml`（`af3512df…55e7cda7`）、`common/annotationsDerived/zh_Hant.xml`（`b8864433…48b0d3e5`）、`common/annotations/en.xml`（`14d0e9bb…e07fb155`）、`common/annotationsDerived/en.xml`（`a4a6c1a4…0ecf622e`） | 同上 | emoji 與符號的中英文名稱與搜尋關鍵字 |
| 方倉自編 | `symbols/categories.txt`、`symbols/blocks-zh.tsv`、`symbols/names-zh.tsv` | GPL-3.0-or-later | 精選分類與排序、區塊中文名稱、CLDR 沒有的常用符號中文名稱 |

```powershell
cargo run --release -p dictc -- import-symbols --unicode data/unicode --cldr data/cldr --categories data/symbols/categories.txt --blocks-zh data/symbols/blocks-zh.tsv --names-zh data/symbols/names-zh.tsv -o data/symbols.tsv
```

- 「所有符號」收一般類別為符號（S*）、標點（P*）與數字符號（No、Nl）的單一字元，共 11,097 個、223 個區塊；emoji 另收 3,966 個完整限定序列中的基本形，膚色與方向變體 1,818 個收在變體表。
- 系統字型畫不出來的符號由輸入法在執行時過濾，資料本身不刪。
