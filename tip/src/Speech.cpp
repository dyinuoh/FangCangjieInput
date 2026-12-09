// SPDX-License-Identifier: GPL-3.0-or-later
#include "Speech.h"

#include <cwchar>

#include "Globals.h"
#include "Log.h"

namespace fc {

namespace {

// 一則訊息最多送幾個 UTF-16 單位（方倉助手那邊也會再截斷）。
constexpr size_t kMaxText = 200;

void OptionsKey(wchar_t* key, size_t cap) {
    DWORD n = GetEnvironmentVariableW(L"FANGCANG_OPTIONS_KEY", key, static_cast<DWORD>(cap));
    if (n == 0 || n >= cap) wcscpy_s(key, cap, L"Software\\FangCang");
}

bool ReadDword(const wchar_t* key, const wchar_t* name, DWORD* out) {
    DWORD v = 0, size = sizeof(v);
    if (RegGetValueW(HKEY_CURRENT_USER, key, name, RRF_RT_REG_DWORD, nullptr, &v, &size) != ERROR_SUCCESS)
        return false;
    *out = v;
    return true;
}

bool IsHanCodePoint(uint32_t c) {
    return c == 0x3007 || (c >= 0x3400 && c <= 0x4DBF) || (c >= 0x4E00 && c <= 0x9FFF) ||
           (c >= 0xF900 && c <= 0xFAFF) || (c >= 0x20000 && c <= 0x2FA1F);
}

bool KeyDown(int vk) { return (GetKeyState(vk) & 0x8000) != 0; }

// 有螢幕閱讀器（朗讀程式、NVDA 等）在執行。
bool ScreenReaderRunning() {
    BOOL on = FALSE;
    return SystemParametersInfoW(SPI_GETSCREENREADER, 0, &on, 0) && on;
}

std::string Utf8(const std::wstring& s) {
    if (s.empty()) return {};
    int n = WideCharToMultiByte(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), nullptr, 0, nullptr, nullptr);
    std::string out(n > 0 ? n : 0, '\0');
    if (n > 0) WideCharToMultiByte(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), out.data(), n, nullptr, nullptr);
    return out;
}

// 管道名稱：\\.\pipe\FangCangSpeech-<工作階段>（與方倉助手相同的規則）。
// 環境變數 FANGCANG_SPEECH_PIPE 可以換掉（整合測試用）。
void PipeName(wchar_t* name, size_t cap) {
    DWORD n = GetEnvironmentVariableW(L"FANGCANG_SPEECH_PIPE", name, static_cast<DWORD>(cap));
    if (n > 0 && n < cap) return;
    DWORD session = 0;
    ProcessIdToSessionId(GetCurrentProcessId(), &session);
    _snwprintf_s(name, cap, _TRUNCATE, L"\\\\.\\pipe\\FangCangSpeech-%lu", session);
}

// 管道的另一端是不是方倉助手（FangCang.exe）。查不到行程資訊時（例如在商店程式裡）放行，
// 管道本身的權限已經限制只有同一使用者能建立。
bool ServerLooksRight(HANDLE pipe) {
    // 整合測試用自己當伺服器。
    wchar_t custom[8];
    if (GetEnvironmentVariableW(L"FANGCANG_SPEECH_PIPE", custom, ARRAYSIZE(custom)) > 0) return true;
    ULONG pid = 0;
    if (!GetNamedPipeServerProcessId(pipe, &pid)) return true;
    HANDLE proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
    if (!proc) return true;
    wchar_t path[MAX_PATH * 2];
    DWORD len = ARRAYSIZE(path);
    const bool got = QueryFullProcessImageNameW(proc, 0, path, &len) != 0;
    CloseHandle(proc);
    if (!got) return true;
    const wchar_t* file = wcsrchr(path, L'\\');
    file = file ? file + 1 : path;
    return _wcsicmp(file, L"FangCang.exe") == 0;
}

// 送一則訊息：連得上就寫，寫不完就取消；絕不等待方倉助手。送出時回傳 true。
// allowForeground 為真時先允許方倉助手把視窗帶到前景（開設定視窗用）。
bool SendLine(const std::string& line, bool allowForeground = false) noexcept {
    wchar_t name[128];
    PipeName(name, ARRAYSIZE(name));
    // 只要求寫入資料的權限；SECURITY_IDENTIFICATION 讓伺服器無法以使用者身分做事。
    HANDLE h = CreateFileW(name, FILE_WRITE_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE, 0, nullptr, OPEN_EXISTING,
                           FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION, nullptr);
    if (h == INVALID_HANDLE_VALUE) return false;  // 方倉助手沒在執行，或管道忙碌：不唸。
    if (!ServerLooksRight(h)) {
        Log(L"發音管道的伺服器不是方倉助手，略過");
        CloseHandle(h);
        return false;
    }
    if (allowForeground) {
        ULONG pid = 0;
        if (GetNamedPipeServerProcessId(h, &pid)) AllowSetForegroundWindow(pid);
    }
    bool sent = false;
    OVERLAPPED ov{};
    ov.hEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    if (ov.hEvent) {
        if (WriteFile(h, line.data(), static_cast<DWORD>(line.size()), nullptr, &ov)) {
            sent = true;
        } else if (GetLastError() == ERROR_IO_PENDING) {
            // 管道緩衝區滿了（方倉助手卡住）：取消，不等。
            if (WaitForSingleObject(ov.hEvent, 0) != WAIT_OBJECT_0) CancelIoEx(h, &ov);
            DWORD n = 0;
            sent = GetOverlappedResult(h, &ov, &n, TRUE) && n == line.size();  // 取消後立刻完成
        }
        CloseHandle(ov.hEvent);
    }
    CloseHandle(h);
    return sent;
}

// 這個程式是不是商店程式（AppContainer）。
bool InAppContainer() {
    HANDLE token = nullptr;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token)) return false;
    DWORD isAc = 0, len = 0;
    const bool ok = GetTokenInformation(token, TokenIsAppContainer, &isAc, sizeof(isAc), &len) != 0;
    CloseHandle(token);
    return ok && isAc != 0;
}

// FangCang.exe：先找輸入法 DLL 旁邊（x64），再找 64 位元的 Program Files（x86 DLL 旁邊沒有）。
std::wstring HelperPath() {
    wchar_t path[MAX_PATH * 2];
    DWORD n = GetModuleFileNameW(g_hInst, path, ARRAYSIZE(path));
    if (n > 0 && n < ARRAYSIZE(path)) {
        std::wstring p(path, n);
        p = p.substr(0, p.find_last_of(L'\\') + 1) + L"FangCang.exe";
        if (GetFileAttributesW(p.c_str()) != INVALID_FILE_ATTRIBUTES) return p;
    }
    wchar_t pf[MAX_PATH];
    n = GetEnvironmentVariableW(L"ProgramW6432", pf, ARRAYSIZE(pf));
    if (n == 0 || n >= ARRAYSIZE(pf)) return {};
    std::wstring p = std::wstring(pf) + L"\\FangCang\\FangCang.exe";
    return GetFileAttributesW(p.c_str()) != INVALID_FILE_ATTRIBUTES ? p : std::wstring();
}

const char* KindName(SpeechKind kind) {
    switch (kind) {
    case SpeechKind::Commit: return "commit";
    case SpeechKind::Select: return "select";
    case SpeechKind::Browse: return "browse";
    case SpeechKind::Mode: return "mode";
    case SpeechKind::Toggle: return "toggle";
    }
    return "commit";
}

}  // namespace

void Speech::OpenHelper(bool speechSettings) noexcept {
    if (SendLine(speechSettings ? "1\topen\tspeech" : "1\topen\tsettings", /*allowForeground=*/true)) return;
    wchar_t custom[8];
    if (GetEnvironmentVariableW(L"FANGCANG_SPEECH_PIPE", custom, ARRAYSIZE(custom)) > 0) return;  // 測試中不啟動
    if (InAppContainer()) {
        Log(L"商店程式裡不啟動方倉助手");
        return;
    }
    const std::wstring exe = HelperPath();
    if (exe.empty()) {
        Log(L"找不到 FangCang.exe");
        return;
    }
    std::wstring cmd = L"\"" + exe + L"\"" + (speechSettings ? L" --speech-settings" : L"");
    STARTUPINFOW si{sizeof(si)};
    PROCESS_INFORMATION pi{};
    if (CreateProcessW(exe.c_str(), cmd.data(), nullptr, nullptr, FALSE, 0, nullptr, nullptr, &si, &pi)) {
        AllowSetForegroundWindow(pi.dwProcessId);
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
    } else {
        Log(L"啟動方倉助手失敗");
    }
}

std::wstring Speech::HanOnly(const std::wstring& text) {
    std::wstring out;
    for (size_t i = 0; i < text.size() && out.size() < kMaxText; ++i) {
        uint32_t c = text[i];
        size_t units = 1;
        if (c >= 0xD800 && c <= 0xDBFF && i + 1 < text.size() && text[i + 1] >= 0xDC00 && text[i + 1] <= 0xDFFF) {
            c = 0x10000 + ((c - 0xD800) << 10) + (text[i + 1] - 0xDC00);
            units = 2;
        }
        if (IsHanCodePoint(c)) out.append(text, i, units);
        i += units - 1;
    }
    return out;
}

void Speech::Reload() noexcept {
    wchar_t key[256];
    OptionsKey(key, ARRAYSIZE(key));
    SpeechOptions o;
    DWORD v = 0;
    if (ReadDword(key, L"Speech", &v)) o.enabled = v != 0;
    if (ReadDword(key, L"SpeakOnCommit", &v)) o.onCommit = v != 0;
    if (ReadDword(key, L"SpeakOnSelect", &v)) o.onSelect = v != 0;
    if (ReadDword(key, L"SpeakOnBrowse", &v)) o.onBrowse = v != 0;
    if (ReadDword(key, L"SpeakMode", &v)) o.onMode = v != 0;
    if (ReadDword(key, L"SpeechPauseWithReader", &v)) o.pauseWithReader = v != 0;
    if (ReadDword(key, L"SpeechHotkey", &v)) o.hotkey = v;
    opts_ = o;
}

bool Speech::IsHotkey(WPARAM vk) const noexcept {
    const bool ctrl = KeyDown(VK_CONTROL), alt = KeyDown(VK_MENU), shift = KeyDown(VK_SHIFT);
    switch (opts_.hotkey) {
    case 1: return vk == VK_OEM_7 && ctrl && alt && !shift;  // Ctrl+Alt+'
    case 2: return vk == VK_OEM_1 && ctrl && alt && !shift;  // Ctrl+Alt+;
    case 3: return vk == VK_OEM_2 && ctrl && alt && !shift;  // Ctrl+Alt+/
    case 4: return vk == VK_F12 && ctrl && shift && !alt;    // Ctrl+Shift+F12
    default: return false;
    }
}

bool Speech::Toggle() noexcept {
    opts_.enabled = !opts_.enabled;
    wchar_t key[256];
    OptionsKey(key, ARRAYSIZE(key));
    const DWORD v = opts_.enabled ? 1 : 0;
    // 寫回登錄，讓其他程式取得焦點時也跟著變。商店程式裡可能寫不進去，那就只在這個程式裡生效。
    if (RegSetKeyValueW(HKEY_CURRENT_USER, key, L"Speech", REG_DWORD, &v, sizeof(v)) != ERROR_SUCCESS)
        Log(L"無法儲存發音開關");
    Say(SpeechKind::Toggle, opts_.enabled ? L"發音開" : L"發音關", false);
    return opts_.enabled;
}

bool Speech::Wants(SpeechKind kind) const noexcept {
    // 切換開關時一律唸出新狀態，讓人知道有沒有切到。
    if (kind == SpeechKind::Toggle) return true;
    if (!opts_.enabled) return false;
    if (opts_.pauseWithReader && ScreenReaderRunning()) return false;
    switch (kind) {
    case SpeechKind::Commit: return opts_.onCommit;
    case SpeechKind::Select: return opts_.onSelect;
    case SpeechKind::Browse: return opts_.onBrowse;
    case SpeechKind::Mode: return opts_.onMode;
    default: return false;
    }
}

void Speech::Say(SpeechKind kind, const std::wstring& text, bool privateField) noexcept {
    try {
        if (privateField || !Wants(kind)) return;
        const bool fixedPhrase = kind == SpeechKind::Mode || kind == SpeechKind::Toggle;
        const std::wstring body = fixedPhrase ? text : HanOnly(text);
        if (body.empty()) return;
        std::string line = "1\t";
        line += KindName(kind);
        line += '\t';
        line += Utf8(body);
        SendLine(line);
    } catch (...) {
    }
}

void HelperPipeName(wchar_t* name, size_t cap) { PipeName(name, cap); }

bool HelperServerLooksRight(HANDLE pipe) { return ServerLooksRight(pipe); }

bool SendHelperLine(const std::string& line, bool allowForeground) noexcept {
    return SendLine(line, allowForeground);
}

std::string ToUtf8(const std::wstring& s) { return Utf8(s); }

std::wstring FromUtf8(const std::string& s) {
    if (s.empty()) return {};
    int n = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, s.data(), static_cast<int>(s.size()), nullptr, 0);
    if (n <= 0) return {};
    std::wstring out(n, L'\0');
    MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, s.data(), static_cast<int>(s.size()), out.data(), n);
    return out;
}

}  // namespace fc
