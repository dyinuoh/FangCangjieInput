// SPDX-License-Identifier: GPL-3.0-or-later
// 方倉助手的符號面板與這個程式之間的連線。
//
// 開面板時連上方倉助手的管道（與發音同一條）、送出文字游標的位置，並且不關這條連線：
// 一條讀取執行緒等方倉助手送回使用者點的符號，收到後投遞給 UI 執行緒上的訊息視窗，
// 再由文字服務以 edit session 正規送出。不用 SendInput、不用剪貼簿。
// 方倉助手沒在執行時開不起來（候選視窗裡的符號表照常可用）。
#pragma once

#include <windows.h>

#include <functional>
#include <string>
#include <vector>

namespace fc {

class SymbolPanel {
public:
    SymbolPanel() = default;
    ~SymbolPanel();
    SymbolPanel(const SymbolPanel&) = delete;
    SymbolPanel& operator=(const SymbolPanel&) = delete;

    // 請方倉助手在 caret（螢幕座標，實體像素）附近開面板，並連著等它送回符號。
    // 在 UI 執行緒呼叫。方倉助手沒在執行時回傳 false。
    bool Open(const RECT& caret);
    // 關掉連線（文字服務停用時）。
    void Close();
    // 連線還在（方倉助手換給別的程式、或結束時會斷）。
    bool IsOpen() const;

    // 把符號表的狀態（標題與符號，使用者在這個程式裡打的搜尋）同步給面板；和上次一樣時不送。
    // 符號表關了時傳空的 title 與 items。
    void SyncState(const std::wstring& title, const std::vector<std::wstring>& items);

    // DLL 卸載時取消註冊訊息視窗類別。
    static void UnregisterClass();

    // 方倉助手送回的符號（在 UI 執行緒上呼叫）。
    std::function<void(const std::wstring&)> onInsert;

private:
    static DWORD WINAPI ReaderThread(void* param);
    static LRESULT CALLBACK WndProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp);
    bool EnsureWindow();

    HWND msgWnd_ = nullptr;
    HANDLE pipe_ = INVALID_HANDLE_VALUE;
    HANDLE stop_ = nullptr;
    HANDLE thread_ = nullptr;
    volatile LONG connected_ = 0;
    std::wstring lastState_;
};

}  // namespace fc
