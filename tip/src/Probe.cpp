// SPDX-License-Identifier: GPL-3.0-or-later
#include "Probe.h"

#include <windows.h>
#include <shlobj.h>

#include <cstdio>

#include "Log.h"

namespace fc {
namespace {

bool IsAppContainer() {
    HANDLE token = nullptr;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token)) return false;
    DWORD isAc = 0, len = 0;
    BOOL ok = GetTokenInformation(token, TokenIsAppContainer, &isAc, sizeof(isAc), &len);
    CloseHandle(token);
    return ok && isAc != 0;
}

}  // namespace

void ProbeJournalWrite() noexcept {
    // KF_FLAG_NO_PACKAGE_REDIRECTION：在商店程式內也取得真正的使用者 LocalAppData，
    // 而不是該套件自己的資料夾。
    PWSTR base = nullptr;
    if (FAILED(SHGetKnownFolderPath(FOLDERID_LocalAppData, KF_FLAG_NO_PACKAGE_REDIRECTION, nullptr,
                                    &base))) {
        return;
    }
    wchar_t dir[MAX_PATH];
    _snwprintf_s(dir, _TRUNCATE, L"%s\\FangCang\\journal", base);
    CoTaskMemFree(base);

    DWORD attr = GetFileAttributesW(dir);
    if (attr == INVALID_FILE_ATTRIBUTES || !(attr & FILE_ATTRIBUTE_DIRECTORY)) return;

    const DWORD pid = GetCurrentProcessId();
    wchar_t file[MAX_PATH];
    _snwprintf_s(file, _TRUNCATE, L"%s\\probe-%lu.log", dir, pid);

    wchar_t exe[MAX_PATH] = L"?";
    DWORD n = GetModuleFileNameW(nullptr, exe, ARRAYSIZE(exe));
    const wchar_t* exeName = exe;
    if (n > 0 && n < ARRAYSIZE(exe)) {
        for (const wchar_t* p = exe; *p; ++p)
            if (*p == L'\\') exeName = p + 1;
    }

    SYSTEMTIME st;
    GetLocalTime(&st);
    wchar_t line[MAX_PATH + 96];
    int len = _snwprintf_s(line, _TRUNCATE, L"%04u-%02u-%02uT%02u:%02u:%02u\t%lu\t%s\t%d\tactivate\n",
                           st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond, pid,
                           exeName, IsAppContainer() ? 1 : 0);
    if (len <= 0) return;

    char utf8[(MAX_PATH + 96) * 3];
    int bytes = WideCharToMultiByte(CP_UTF8, 0, line, len, utf8, sizeof(utf8), nullptr, nullptr);
    if (bytes <= 0) return;

    HANDLE h = CreateFileW(file, FILE_APPEND_DATA, FILE_SHARE_READ | FILE_SHARE_WRITE, nullptr,
                           OPEN_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
    if (h == INVALID_HANDLE_VALUE) {
        LogF(L"學習記錄原型：無法寫入 %s（錯誤 %lu）", file, GetLastError());
        return;
    }
    DWORD written = 0;
    WriteFile(h, utf8, static_cast<DWORD>(bytes), &written, nullptr);
    CloseHandle(h);
}

}  // namespace fc
