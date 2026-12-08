// SPDX-License-Identifier: GPL-3.0-or-later
// 除錯訊息：只送到 OutputDebugString（可用 DebugView 檢視），不寫檔、不記錄打字內容。
#pragma once

#include <windows.h>

#include <cstdarg>
#include <cstdio>

namespace fc {

inline void Log(const wchar_t* msg) {
    wchar_t buf[512];
    _snwprintf_s(buf, _TRUNCATE, L"[FangCang] %s\n", msg);
    OutputDebugStringW(buf);
}

inline void LogF(const wchar_t* fmt, ...) {
    wchar_t msg[480];
    va_list ap;
    va_start(ap, fmt);
    _vsnwprintf_s(msg, _TRUNCATE, fmt, ap);
    va_end(ap);
    Log(msg);
}

}  // namespace fc
