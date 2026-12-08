// SPDX-License-Identifier: GPL-3.0-or-later
// 使用者資料：學習記錄（journal）與使用者詞庫快照（user.snap）。
//
// 位置：%LOCALAPPDATA%\FangCang\（商店程式內也用真正的使用者資料夾，不用套件自己的）；
// 環境變數 FANGCANG_USER_DIR 可改到別處（整合測試用）。資料夾與 ACL 由方倉助手建立。
//
// - 學習記錄：每個行程寫自己的 journal\<pid>.log，每次只附加幾行（開檔、寫、關檔），
//   方倉助手合併後刪除。
// - 快照：只由方倉助手寫入。各行程在取得焦點時看修改時間，變了才重新讀進記憶體
//   （檔案很小，複製一份，不保持開啟，助手可以隨時換掉它）。
#pragma once

#include <cstdint>
#include <string>

#include "fangcang_core.h"

namespace fc {

// 使用者資料夾（結尾不含反斜線）；取不到時回傳空字串。
const std::wstring& UserDataDir();

// 把引擎產生的學習記錄（UTF-8 行）附加到本行程的 journal。失敗只記錄除錯訊息。
void AppendJournal(const std::string& lines) noexcept;

// 快照有變（或 generation 還沒看過）時，把目前的快照交給引擎（沒有快照時給 NULL）。
// generation 由呼叫端保存，用來判斷這個引擎是否已拿到最新的快照。
void SyncUserDict(FcEngine* engine, uint64_t* generation) noexcept;

// DLL 卸載時釋放快照。
void ReleaseUserStore() noexcept;

}  // namespace fc
