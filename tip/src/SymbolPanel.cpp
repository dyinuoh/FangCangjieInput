// SPDX-License-Identifier: GPL-3.0-or-later
#include "SymbolPanel.h"

#include <cstdio>
#include <cstring>
#include <memory>
#include <new>

#include "Globals.h"
#include "Log.h"
#include "Speech.h"

namespace fc {
namespace {

constexpr wchar_t kClassName[] = L"FangCangSymbolPanelLink";
constexpr UINT WM_PANEL_INSERT = WM_APP + 1;
// 一則訊息的上限（方倉助手送回的只有一個符號）。
constexpr DWORD kMaxMessage = 1024;
// 一次同步給面板的狀態最多幾個位元組（方倉助手那邊的上限是 16 KB）。
constexpr size_t kMaxState = 15000;
// 送回的符號最多幾個 UTF-16 單位。
constexpr size_t kMaxSymbol = 32;

ATOM g_class = 0;

// 方倉助手送回的一行：`1<Tab>insert<Tab>符號`。不合格時回傳空字串。
std::wstring ParseInsert(const std::string& line) {
    std::string s = line;
    while (!s.empty() && (s.back() == '\n' || s.back() == '\r')) s.pop_back();
    const std::string prefix = "1\tinsert\t";
    if (s.compare(0, prefix.size(), prefix) != 0) return {};
    std::wstring text = FromUtf8(s.substr(prefix.size()));
    if (text.empty() || text.size() > kMaxSymbol) return {};
    for (wchar_t c : text) {
        if (c < 0x20 || c == 0x7F) return {};
    }
    return text;
}

}  // namespace

void SymbolPanel::UnregisterClass() {
    if (g_class) {
        ::UnregisterClassW(kClassName, g_hInst);
        g_class = 0;
    }
}

SymbolPanel::~SymbolPanel() {
    Close();
    if (msgWnd_) {
        DestroyWindow(msgWnd_);
        msgWnd_ = nullptr;
    }
}

bool SymbolPanel::EnsureWindow() {
    if (msgWnd_) return true;
    if (!g_class) {
        WNDCLASSEXW wc{sizeof(wc)};
        wc.lpfnWndProc = WndProc;
        wc.hInstance = g_hInst;
        wc.lpszClassName = kClassName;
        g_class = RegisterClassExW(&wc);
        if (!g_class && GetLastError() == ERROR_CLASS_ALREADY_EXISTS) g_class = 1;
        if (!g_class) return false;
    }
    msgWnd_ = CreateWindowExW(0, kClassName, L"", 0, 0, 0, 0, 0, HWND_MESSAGE, nullptr, g_hInst, this);
    return msgWnd_ != nullptr;
}

bool SymbolPanel::IsOpen() const { return InterlockedCompareExchange(const_cast<LONG*>(&connected_), 0, 0) != 0; }

bool SymbolPanel::Open(const RECT& caret) {
    Close();
    if (!EnsureWindow()) return false;
    wchar_t name[128];
    HelperPipeName(name, ARRAYSIZE(name));
    // 讀寫都要：寫一次 panel 訊息，之後一直讀方倉助手送回的符號。
    HANDLE h = CreateFileW(name, FILE_READ_DATA | FILE_WRITE_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE, 0, nullptr,
                           OPEN_EXISTING, FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                           nullptr);
    if (h == INVALID_HANDLE_VALUE) {
        Log(L"符號面板：方倉助手沒在執行");
        return false;
    }
    if (!HelperServerLooksRight(h)) {
        Log(L"符號面板：管道的伺服器不是方倉助手，略過");
        CloseHandle(h);
        return false;
    }
    DWORD mode = PIPE_READMODE_MESSAGE;
    SetNamedPipeHandleState(h, &mode, nullptr, nullptr);

    char line[96];
    _snprintf_s(line, _TRUNCATE, "1\tpanel\t%ld %ld %ld %ld", caret.left, caret.top, caret.right, caret.bottom);
    bool sent = false;
    OVERLAPPED ov{};
    ov.hEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    if (ov.hEvent) {
        const DWORD len = static_cast<DWORD>(strlen(line));
        DWORD n = 0;
        if (WriteFile(h, line, len, nullptr, &ov)) {
            sent = true;
        } else if (GetLastError() == ERROR_IO_PENDING) {
            if (WaitForSingleObject(ov.hEvent, 0) != WAIT_OBJECT_0) CancelIoEx(h, &ov);
            sent = GetOverlappedResult(h, &ov, &n, TRUE) && n == len;
        }
        CloseHandle(ov.hEvent);
    }
    if (!sent) {
        CloseHandle(h);
        return false;
    }
    pipe_ = h;
    stop_ = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    InterlockedExchange(&connected_, 1);
    // 讀取執行緒握著 DLL 的參考，DLL 不會在它還在跑時卸載。
    DllAddRef();
    thread_ = stop_ ? CreateThread(nullptr, 0, ReaderThread, this, 0, nullptr) : nullptr;
    if (!thread_) {
        DllRelease();
        InterlockedExchange(&connected_, 0);
        if (stop_) CloseHandle(stop_);
        stop_ = nullptr;
        CloseHandle(pipe_);
        pipe_ = INVALID_HANDLE_VALUE;
        return false;
    }
    lastState_.clear();
    return true;
}

void SymbolPanel::Close() {
    if (thread_) {
        SetEvent(stop_);
        WaitForSingleObject(thread_, INFINITE);
        CloseHandle(thread_);
        thread_ = nullptr;
    }
    if (stop_) {
        CloseHandle(stop_);
        stop_ = nullptr;
    }
    if (pipe_ != INVALID_HANDLE_VALUE) {
        CloseHandle(pipe_);
        pipe_ = INVALID_HANDLE_VALUE;
    }
    InterlockedExchange(&connected_, 0);
    // 已投遞、還沒處理的符號：丟掉。
    if (msgWnd_) {
        MSG m;
        while (PeekMessageW(&m, msgWnd_, WM_PANEL_INSERT, WM_PANEL_INSERT, PM_REMOVE))
            delete reinterpret_cast<std::wstring*>(m.lParam);
    }
}

DWORD WINAPI SymbolPanel::ReaderThread(void* param) {
    auto* self = static_cast<SymbolPanel*>(param);
    HANDLE ev = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    std::string buf(kMaxMessage, '\0');
    while (ev) {
        OVERLAPPED ov{};
        ov.hEvent = ev;
        ResetEvent(ev);
        DWORD n = 0;
        BOOL ok = ReadFile(self->pipe_, buf.data(), kMaxMessage, nullptr, &ov);
        if (!ok && GetLastError() == ERROR_IO_PENDING) {
            HANDLE waits[2] = {ev, self->stop_};
            if (WaitForMultipleObjects(2, waits, FALSE, INFINITE) != WAIT_OBJECT_0) {
                CancelIoEx(self->pipe_, &ov);
                GetOverlappedResult(self->pipe_, &ov, &n, TRUE);
                break;
            }
            ok = GetOverlappedResult(self->pipe_, &ov, &n, FALSE);
        } else if (ok) {
            ok = GetOverlappedResult(self->pipe_, &ov, &n, FALSE);
        }
        if (!ok) {
            // ERROR_MORE_DATA：太長，丟掉這則；其他錯誤（方倉助手關掉或換給別的程式）就結束。
            if (GetLastError() == ERROR_MORE_DATA) {
                char discard[256];
                DWORD m = 0;
                OVERLAPPED ov2{};
                ov2.hEvent = ev;
                while (true) {
                    ResetEvent(ev);
                    BOOL r = ReadFile(self->pipe_, discard, sizeof(discard), nullptr, &ov2);
                    if (!r && GetLastError() == ERROR_IO_PENDING) r = GetOverlappedResult(self->pipe_, &ov2, &m, TRUE);
                    if (r || GetLastError() != ERROR_MORE_DATA) break;
                }
                continue;
            }
            break;
        }
        std::wstring text = ParseInsert(buf.substr(0, n));
        if (text.empty()) continue;
        auto* p = new (std::nothrow) std::wstring(std::move(text));
        if (p && !PostMessageW(self->msgWnd_, WM_PANEL_INSERT, 0, reinterpret_cast<LPARAM>(p))) delete p;
    }
    if (ev) CloseHandle(ev);
    InterlockedExchange(&self->connected_, 0);
    DllRelease();
    return 0;
}

void SymbolPanel::SyncState(const std::wstring& title, const std::vector<std::wstring>& items) {
    if (!IsOpen()) return;
    std::wstring body;
    if (!title.empty() || !items.empty()) {
        body = title;
        for (const std::wstring& s : items) {
            if (body.size() + s.size() + 1 > kMaxState / 3) break;  // UTF-8 最多三倍
            body += L'\x1f';
            body += s;
        }
    }
    if (body == lastState_) return;
    lastState_ = body;
    SendHelperLine("1\tsymstate\t" + ToUtf8(body));
}

LRESULT CALLBACK SymbolPanel::WndProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_NCCREATE) {
        auto* cs = reinterpret_cast<CREATESTRUCTW*>(lp);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(cs->lpCreateParams));
    }
    if (msg == WM_PANEL_INSERT) {
        std::unique_ptr<std::wstring> text(reinterpret_cast<std::wstring*>(lp));
        auto* self = reinterpret_cast<SymbolPanel*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
        if (self && text && self->onInsert) {
            try {
                self->onInsert(*text);
            } catch (...) {
            }
        }
        return 0;
    }
    if (msg == WM_NCDESTROY) SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
    return DefWindowProcW(hwnd, msg, wp, lp);
}

}  // namespace fc
