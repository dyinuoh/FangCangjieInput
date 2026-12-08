// SPDX-License-Identifier: GPL-3.0-or-later
#include "UserStore.h"

#include <windows.h>
#include <shlobj.h>

#include <cstdio>
#include <vector>

#include "Log.h"

namespace fc {
namespace {

constexpr LONGLONG kMaxSnapBytes = 64LL * 1024 * 1024;

INIT_ONCE g_dirOnce = INIT_ONCE_STATIC_INIT;
std::wstring* g_dir = nullptr;

BOOL CALLBACK InitDir(PINIT_ONCE, PVOID, PVOID*) {
    static std::wstring dir;
    wchar_t env[MAX_PATH];
    DWORD n = GetEnvironmentVariableW(L"FANGCANG_USER_DIR", env, ARRAYSIZE(env));
    if (n > 0 && n < ARRAYSIZE(env)) {
        dir.assign(env, n);
    } else {
        // KF_FLAG_NO_PACKAGE_REDIRECTION：在商店程式內也取得真正的使用者 LocalAppData。
        PWSTR base = nullptr;
        if (SUCCEEDED(SHGetKnownFolderPath(FOLDERID_LocalAppData, KF_FLAG_NO_PACKAGE_REDIRECTION, nullptr,
                                           &base))) {
            dir = std::wstring(base) + L"\\FangCang";
        }
        CoTaskMemFree(base);
    }
    while (!dir.empty() && (dir.back() == L'\\' || dir.back() == L'/')) dir.pop_back();
    g_dir = &dir;
    return TRUE;
}

// 快照：程序內共用一份。
SRWLOCK g_snapLock = SRWLOCK_INIT;
FcDict* g_snap = nullptr;
FILETIME g_snapTime{};
ULONGLONG g_snapSize = 0;
bool g_snapExists = false;
uint64_t g_generation = 1;

FcDict* ReadSnapshot(const std::wstring& file) {
    HANDLE h = CreateFileW(file.c_str(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                           nullptr, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
    if (h == INVALID_HANDLE_VALUE) return nullptr;
    FcDict* dict = nullptr;
    LARGE_INTEGER size{};
    if (GetFileSizeEx(h, &size) && size.QuadPart > 0 && size.QuadPart <= kMaxSnapBytes) {
        std::vector<uint8_t> buf(static_cast<size_t>(size.QuadPart));
        DWORD read = 0;
        if (ReadFile(h, buf.data(), static_cast<DWORD>(buf.size()), &read, nullptr) && read == buf.size())
            dict = fc_dict_open(buf.data(), buf.size());
    }
    CloseHandle(h);
    if (!dict) LogF(L"使用者詞庫快照 %s 無效，略過", file.c_str());
    return dict;
}

}  // namespace

const std::wstring& UserDataDir() {
    InitOnceExecuteOnce(&g_dirOnce, InitDir, nullptr, nullptr);
    static const std::wstring empty;
    return g_dir ? *g_dir : empty;
}

void AppendJournal(const std::string& lines) noexcept {
    try {
        if (lines.empty()) return;
        const std::wstring& base = UserDataDir();
        if (base.empty()) return;
        const std::wstring dir = base + L"\\journal";
        // 一般程式可以自己建資料夾；商店程式要等方倉助手建好並設定權限。
        CreateDirectoryW(base.c_str(), nullptr);
        CreateDirectoryW(dir.c_str(), nullptr);
        wchar_t file[MAX_PATH * 2];
        _snwprintf_s(file, _TRUNCATE, L"%s\\%lu.log", dir.c_str(), GetCurrentProcessId());
        HANDLE h = CreateFileW(file, FILE_APPEND_DATA, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                               nullptr, OPEN_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
        if (h == INVALID_HANDLE_VALUE) {
            LogF(L"無法寫入學習記錄（錯誤 %lu）", GetLastError());
            return;
        }
        DWORD written = 0;
        WriteFile(h, lines.data(), static_cast<DWORD>(lines.size()), &written, nullptr);
        CloseHandle(h);
    } catch (...) {
    }
}

void SyncUserDict(FcEngine* engine, uint64_t* generation) noexcept {
    try {
        if (!engine || !generation) return;
        const std::wstring& base = UserDataDir();
        WIN32_FILE_ATTRIBUTE_DATA fa{};
        const std::wstring file = base + L"\\user.snap";
        const bool exists = !base.empty() && GetFileAttributesExW(file.c_str(), GetFileExInfoStandard, &fa);
        const ULONGLONG size = exists ? (static_cast<ULONGLONG>(fa.nFileSizeHigh) << 32) | fa.nFileSizeLow : 0;

        AcquireSRWLockExclusive(&g_snapLock);
        const bool changed = exists != g_snapExists ||
                             (exists && (CompareFileTime(&fa.ftLastWriteTime, &g_snapTime) != 0 || size != g_snapSize));
        if (changed) {
            FcDict* next = exists ? ReadSnapshot(file) : nullptr;
            if (g_snap) fc_dict_release(g_snap);
            g_snap = next;
            g_snapExists = exists;
            g_snapTime = fa.ftLastWriteTime;
            g_snapSize = size;
            ++g_generation;
        }
        if (*generation != g_generation) {
            // 引擎持有自己的參考；之後換掉 g_snap 不影響它。
            fc_engine_set_user_dict(engine, g_snap);
            *generation = g_generation;
        }
        ReleaseSRWLockExclusive(&g_snapLock);
    } catch (...) {
    }
}

void ReleaseUserStore() noexcept {
    AcquireSRWLockExclusive(&g_snapLock);
    if (g_snap) fc_dict_release(g_snap);
    g_snap = nullptr;
    g_snapExists = false;
    g_snapTime = FILETIME{};
    ++g_generation;
    ReleaseSRWLockExclusive(&g_snapLock);
}

}  // namespace fc
