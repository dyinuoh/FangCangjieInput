/* SPDX-License-Identifier: GPL-3.0-or-later */
/*
 * fangcang_core.h：fangcang-core（Rust）的 C ABI。實作見 core/src/ffi.rs。
 *
 * 字串一律為 UTF-16：函式回傳完整長度（UTF-16 單位數，不含結尾 0），
 * 最多寫入 cap 個單位，不寫結尾 0。可先以 buf = NULL、cap = 0 取長度。
 * 所有函式不會丟出例外或讓 panic 穿過邊界；指標參數可為 NULL。
 */
#ifndef FANGCANG_CORE_H
#define FANGCANG_CORE_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define FC_ABI_VERSION 10u

#define FC_KEY_CHAR      1u  /* 可列印 ASCII（0x21–0x7E），放在 FcKey.ch */
#define FC_KEY_SPACE     2u
#define FC_KEY_BACKSPACE 3u
#define FC_KEY_ESCAPE    4u
#define FC_KEY_ENTER     5u
#define FC_KEY_OTHER     6u
#define FC_KEY_UP        7u
#define FC_KEY_DOWN      8u
#define FC_KEY_LEFT      9u
#define FC_KEY_RIGHT     10u
#define FC_KEY_PAGEUP    11u
#define FC_KEY_PAGEDOWN  12u
#define FC_KEY_HOME      13u
#define FC_KEY_END       14u
#define FC_KEY_DELETE    15u
#define FC_KEY_TAB       16u

#define FC_MOD_SHIFT 1u
#define FC_MOD_CTRL  2u
#define FC_MOD_ALT   4u

#define FC_MODE_CHINESE   1u
#define FC_MODE_FULLWIDTH 2u

/* fc_engine_set_option 的選項 */
#define FC_OPT_PREEDIT     1u  /* 組字區：1 = 開（預設）、0 = 選字即送出 */
#define FC_OPT_ASSOCIATION 2u  /* 聯想詞：1 = 開（預設） */
#define FC_OPT_WORD_RULE   3u  /* 構詞規則：1 = 首尾四碼（預設）、2 = RIME 五碼構詞 */
#define FC_OPT_CHAR_FIRST  4u  /* 單字全碼優先：1 = 開（預設） */
#define FC_OPT_LEARNING    5u  /* 從使用者的選擇學習：1 = 開（預設） */
#define FC_OPT_TABLES      6u  /* 碼表：1 = 三代（預設）、2 = 五代、3 = 三代主五代輔、4 = 五代主三代輔 */
#define FC_OPT_QUICK       7u  /* 簡易（速成）：1 = 開 */
#define FC_OPT_IDIOM       8u  /* 成語快打：1 = 可以連按兩下逗號進入成語快打模式（預設關） */
#define FC_OPT_IDIOM_PREFIX_ONLY 9u  /* 成語快打只用一個字比對時只找開頭：1 = 開（預設關，比對任何位置） */
#define FC_OPT_SIMPLIFIED  10u  /* 打繁出簡：組字區、候選與送出的字轉成簡體。1 = 開（預設關） */
#define FC_OPT_TW_PHRASES  11u  /* 打繁出簡時台灣用詞也換成大陸用詞：1 = 開（預設開） */
#define FC_OPT_SHOW_TRAD   12u  /* 打繁出簡時候選提示標出繁體原字：1 = 開（預設開） */
#define FC_OPT_CTRL_PUNCT  13u  /* 中文模式 Ctrl＋符號鍵送出中文標點／全形符號：1 = 開（預設開） */
#define FC_OPT_CONVERT     14u  /* 格式轉換：1 = 可以連按兩下句點進入格式轉換模式（預設關） */
#define FC_OPT_CONVERT_KINDS 15u  /* 格式轉換列出的類別：FC_CONVERT_* 的組合（預設 127 全部） */
#define FC_OPT_CONVERT_ROC_FIRST 16u  /* 格式轉換的日期民國年排前面：1 = 是（預設） */

/* 格式轉換的類別（FC_OPT_CONVERT_KINDS） */
#define FC_CONVERT_NUMBER 1u
#define FC_CONVERT_DATE   2u
#define FC_CONVERT_TIME   4u
#define FC_CONVERT_CALC   8u
#define FC_CONVERT_PHONE  16u
#define FC_CONVERT_RADIX  32u
#define FC_CONVERT_UNIT   64u
#define FC_CONVERT_ALL    127u

/* 特殊模式 */
#define FC_SPECIAL_NONE    0u
#define FC_SPECIAL_CONVERT 1u  /* 格式轉換 */
#define FC_SPECIAL_IDIOM   2u  /* 成語快打 */

/* fc_engine_add_word 的結果 */
#define FC_ADD_WORD_INVALID 0  /* 不是 2～8 個漢字 */
#define FC_ADD_WORD_ADDED   1
#define FC_ADD_WORD_EXISTS  2  /* 本來就有這個詞 */
#define FC_ADD_WORD_PRIVATE 3  /* 私密欄位，不加 */
#define FC_ADD_WORD_SIMPLIFIED 4  /* 打繁出簡時含有簡體字，要用繁體加 */

/* fc_engine_preedit_attrs 的值 */
#define FC_ATTR_INPUT     0u  /* 正在打的字根 */
#define FC_ATTR_CONVERTED 1u  /* 已放入組字區的字 */
#define FC_ATTR_TARGET    2u  /* 正在改的字 */

#define FC_TABLE_CANGJIE3 1u
#define FC_TABLE_CANGJIE5 2u

typedef struct FcDict FcDict;
typedef struct FcEngine FcEngine;

typedef struct FcKey {
    uint32_t kind;      /* FC_KEY_* */
    uint32_t ch;        /* kind == FC_KEY_CHAR 時的字元，已套用 Shift 與 Caps Lock */
    uint32_t modifiers; /* FC_MOD_* 的組合 */
} FcKey;

typedef struct FcPageInfo {
    uint32_t total;      /* 候選總數；0 表示不該顯示候選視窗 */
    uint32_t page_start; /* 本頁第一個候選的絕對位置 */
    uint32_t page_len;   /* 本頁候選數 */
    uint32_t highlight;  /* 反白候選的絕對位置 */
    uint32_t page_size;  /* 每頁上限 */
} FcPageInfo;

uint32_t fc_abi_version(void);

/* 從記憶體載入 system.fcd（內部複製一份）；失敗回傳 NULL。 */
FcDict *fc_dict_open(const uint8_t *data, size_t len);
/* 同上，但不複製：直接查詢 data（例如記憶體對映的檔案），各行程共用實體記憶體。
 * data 必須在詞庫與所有以它建立的引擎都釋放之前保持有效、內容不變。 */
FcDict *fc_dict_open_static(const uint8_t *data, size_t len);
/* 釋放詞庫控制代碼；已建立的引擎仍可使用。 */
void fc_dict_release(FcDict *dict);

FcEngine *fc_engine_new(const FcDict *dict);
void fc_engine_free(FcEngine *engine);
/* 切換主碼表（FC_TABLE_*）；成功回傳 1。 */
int32_t fc_engine_set_table(FcEngine *engine, uint32_t table);

/* 設定選項（FC_OPT_*）；成功回傳 1。 */
int32_t fc_engine_set_option(FcEngine *engine, uint32_t option, uint32_t value);

/* 模式（FC_MODE_* 的組合）。從中文切到英文時，組字區的字與打到一半的碼放進待送出文字。 */
uint32_t fc_engine_get_mode(const FcEngine *engine);
void fc_engine_set_mode(FcEngine *engine, uint32_t mode);

/* 是否要吃這個鍵，不改變狀態（OnTestKeyDown 用）。1 = 吃。 */
int32_t fc_engine_test_key(const FcEngine *engine, const FcKey *key);
/* 處理按鍵（OnKeyDown 用）。1 = 吃。放行的鍵也可能讓聯想詞消失。 */
int32_t fc_engine_process_key(FcEngine *engine, const FcKey *key);
/* 清掉一切，不送出。 */
void fc_engine_reset(FcEngine *engine);
/* 把組字區已選好的字放進待送出文字（丟掉打到一半的碼），其餘清掉。 */
void fc_engine_flush(FcEngine *engine);

/* 換上使用者詞庫快照（user.snap，以 fc_dict_open 載入）；NULL 表示沒有。
   引擎持有自己的參考，呼叫後可立即 fc_dict_release。 */
void fc_engine_set_user_dict(FcEngine *engine, const FcDict *dict);

/* 私密欄位（例如密碼）：1 = 不學習、不寫學習記錄。 */
void fc_engine_set_private(FcEngine *engine, int32_t private_field);

/* 組字區裡已選好的字（不含打到一半的碼）；回傳完整長度（UTF-16 單位），最多寫 cap 個。 */
size_t fc_engine_chosen_text(const FcEngine *engine, uint16_t *buf, size_t cap);
/* 手動加詞：text 為 UTF-16（len 個單位）；NULL 或 len = 0 時取組字區裡已選好的字。回傳 FC_ADD_WORD_*。 */
int32_t fc_engine_add_word(FcEngine *engine, const uint16_t *text, size_t len);

/* 取走累積的學習記錄（UTF-8，每筆一行，以換行結尾），回傳位元組數。
   cap 小於全長時不寫入也不取走（可先以 cap = 0 取得長度）；否則寫入並清空。 */
size_t fc_engine_take_journal(FcEngine *engine, uint8_t *buf, size_t cap);
/* 組字區有內容（已選的字、打到一半的碼或符號選單）。 */
int32_t fc_engine_is_composing(const FcEngine *engine);

/* 組字區文字（已選的字與游標處的字根）。 */
size_t fc_engine_preedit(const FcEngine *engine, uint16_t *buf, size_t cap);
/* 組字區游標位置（UTF-16 單位）。 */
size_t fc_engine_preedit_caret(const FcEngine *engine);
/* 組字區每個 UTF-16 單位的顯示屬性（FC_ATTR_*）；回傳完整長度，最多寫 cap 個。 */
size_t fc_engine_preedit_attrs(const FcEngine *engine, uint8_t *buf, size_t cap);
/* 待送出的文字；讀完後呼叫 fc_engine_clear_commit。 */
size_t fc_engine_commit(const FcEngine *engine, uint16_t *buf, size_t cap);
void fc_engine_clear_commit(FcEngine *engine);

/* 候選清單。index 為絕對位置。打繁出簡時回傳轉換後的簡體（符號照原樣）。 */
void fc_engine_page_info(const FcEngine *engine, FcPageInfo *out);
size_t fc_engine_candidate(const FcEngine *engine, size_t index, uint16_t *buf, size_t cap);
/* 目前的候選是聯想詞（以 Shift+數字選取）時回傳 1。 */
int32_t fc_engine_is_association(const FcEngine *engine);

/* 讀選項（FC_OPT_*）目前的值；未知的選項回傳 0。 */
uint32_t fc_engine_get_option(const FcEngine *engine, uint32_t option);
/* 有「，」（「。」）在等第二下（連按兩下進入成語快打或格式轉換）時回傳 1：約 0.5 秒後呼叫 fc_engine_tick。
   等待期間 fc_engine_test_key 對任何鍵都回傳 1；fc_engine_process_key 回傳 0（放行）時仍要送出 commit。 */
int32_t fc_engine_comma_pending(const FcEngine *engine);
/* 時間到了：送出還在等第二下逗號的「，」。組字區或送出文字有變時回傳 1。 */
int32_t fc_engine_tick(FcEngine *engine);
/* 目前的特殊模式（FC_SPECIAL_*）。模式中組字區前面有【數】／【成】標籤，候選視窗要一直顯示（見 fc_engine_mode_header）。 */
uint32_t fc_engine_special_mode(const FcEngine *engine);
/* 進入或離開模式（右鍵選單用）：已在這個模式就離開，否則進入（功能沒開、英文模式、密碼欄位時不行）。
   狀態有變時回傳 1；進入時組字區的字放進待送出文字。 */
int32_t fc_engine_toggle_special(FcEngine *engine, uint32_t mode);
/* 取走進出模式的事件：0 = 沒有；否則 FC_SPECIAL_* × 2，進入時再加 1
   （3 = 進入格式轉換、2 = 離開格式轉換、5 = 進入成語快打、4 = 離開成語快打）。 */
uint32_t fc_engine_take_mode_event(FcEngine *engine);
/* 模式的標題（候選視窗最上面一行，例如「格式轉換　Esc 離開」）；不在模式中為空字串。 */
size_t fc_engine_mode_header(const FcEngine *engine, uint16_t *buf, size_t cap);
/* 模式中沒有候選時的提示（例如「打一兩個字找成語」）；沒有時為空字串。 */
size_t fc_engine_mode_hint(const FcEngine *engine, uint16_t *buf, size_t cap);
/* 本地時間與 UTC 的差（分鐘，台灣為 480），格式轉換的「今天」「現在」用。 */
void fc_engine_set_utc_offset(FcEngine *engine, int32_t minutes);
/* 候選的提示：倉頡字根；聯想詞為選取方式；符號沒有提示。 */
size_t fc_engine_candidate_comment(const FcEngine *engine, size_t index, uint16_t *buf, size_t cap);
/* 選第 index 個候選（放入組字區或送出）；成功回傳 1。 */
int32_t fc_engine_select_candidate(FcEngine *engine, size_t index);
/* 把反白移到第 index 個候選；成功回傳 1。 */
int32_t fc_engine_set_highlight(FcEngine *engine, size_t index);

/* 符號表標頭：分頁名稱以 Tab（U+0009）分隔；不在分頁畫面時（搜尋、分類清單、區塊、變體）是一個標題。
   符號表沒開時為空字串。 */
size_t fc_engine_symbol_header(const FcEngine *engine, uint16_t *buf, size_t cap);
/* 標頭中目前的分頁；符號表沒開時為 -1。 */
int32_t fc_engine_symbol_tab(const FcEngine *engine);

/* 字型檢查：這段文字（UTF-16，len 個單位）系統字型畫得出來時回傳非 0。 */
typedef int32_t (*FcRenderCheck)(void *ctx, const uint16_t *text, size_t len);
/* 設定字型檢查；符號表不列出檢查不通過的符號（碼位輸入除外）。check 為 NULL 時全部列出。
   check 與 ctx 須在引擎釋放或改設之前保持有效；檢查在處理按鍵的執行緒上呼叫，結果由引擎快取。 */
void fc_engine_set_render_check(FcEngine *engine, FcRenderCheck check, void *ctx);

/* 方倉助手的符號面板送來的符號（UTF-16，len 個單位）：記成最近使用並送出（之後照常取 commit）。成功時回傳 1。 */
int32_t fc_engine_insert_symbol(FcEngine *engine, const uint16_t *text, size_t len);

#ifdef __cplusplus
}
#endif

#endif /* FANGCANG_CORE_H */
