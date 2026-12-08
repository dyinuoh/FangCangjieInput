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

#define FC_ABI_VERSION 1u

#define FC_KEY_LETTER    1u
#define FC_KEY_SPACE     2u
#define FC_KEY_BACKSPACE 3u
#define FC_KEY_ESCAPE    4u
#define FC_KEY_ENTER     5u
#define FC_KEY_OTHER     6u

#define FC_MOD_SHIFT 1u
#define FC_MOD_CTRL  2u
#define FC_MOD_ALT   4u

#define FC_TABLE_CANGJIE3 1u
#define FC_TABLE_CANGJIE5 2u

typedef struct FcDict FcDict;
typedef struct FcEngine FcEngine;

typedef struct FcKey {
    uint32_t kind;      /* FC_KEY_* */
    uint32_t letter;    /* kind == FC_KEY_LETTER 時為 'a'–'z'（大寫會轉小寫） */
    uint32_t modifiers; /* FC_MOD_* 的組合 */
} FcKey;

uint32_t fc_abi_version(void);

/* 從記憶體載入 system.fcd（內部複製一份）；失敗回傳 NULL。 */
FcDict *fc_dict_open(const uint8_t *data, size_t len);
/* 釋放詞庫控制代碼；已建立的引擎仍可使用。 */
void fc_dict_release(FcDict *dict);

FcEngine *fc_engine_new(const FcDict *dict);
void fc_engine_free(FcEngine *engine);
/* 切換主碼表（FC_TABLE_*）；成功回傳 1。 */
int32_t fc_engine_set_table(FcEngine *engine, uint32_t table);

/* 是否要吃這個鍵，不改變狀態（OnTestKeyDown 用）。1 = 吃。 */
int32_t fc_engine_test_key(const FcEngine *engine, const FcKey *key);
/* 處理按鍵（OnKeyDown 用）。1 = 吃。 */
int32_t fc_engine_process_key(FcEngine *engine, const FcKey *key);
void fc_engine_reset(FcEngine *engine);
int32_t fc_engine_is_composing(const FcEngine *engine);

/* 組字區文字（字根）。 */
size_t fc_engine_preedit(const FcEngine *engine, uint16_t *buf, size_t cap);
/* 待送出的文字；讀完後呼叫 fc_engine_clear_commit。 */
size_t fc_engine_commit(const FcEngine *engine, uint16_t *buf, size_t cap);
void fc_engine_clear_commit(FcEngine *engine);

size_t fc_engine_candidate_count(const FcEngine *engine);
size_t fc_engine_candidate(const FcEngine *engine, size_t index, uint16_t *buf, size_t cap);

#ifdef __cplusplus
}
#endif

#endif /* FANGCANG_CORE_H */
