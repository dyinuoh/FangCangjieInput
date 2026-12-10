// SPDX-License-Identifier: GPL-3.0-or-later
// 候選視窗：DLL 自己建立的 Win32 彈出視窗，以 Direct2D／DirectWrite 繪製。
//
// - 永不搶焦點（WS_EX_NOACTIVATE），owner 取自應用程式的視窗。
// - 外觀對齊 Win11：圓角、跟隨淺色／深色與強調色，高對比時改用系統色。
// - 依所在螢幕的 DPI 縮放；視窗本身以 per-monitor v2 建立（執行緒層級 DPI context）。
// - 無障礙：automation ID 為 IME_Candidate_Window，顯示／隱藏／改變時發 IME WinEvent，
//   Name 為反白候選與位置，改變時發 UIA 屬性變更事件。
#pragma once

#include <windows.h>
#include <d2d1.h>
#include <dwrite.h>
#include <wrl/client.h>

#include <functional>
#include <vector>

#include "CoreEngine.h"

namespace fc {

class CandidateUia;

class CandidateWindow {
public:
    CandidateWindow();
    ~CandidateWindow();

    CandidateWindow(const CandidateWindow&) = delete;
    CandidateWindow& operator=(const CandidateWindow&) = delete;

    // 更新內容並在 textRect（螢幕座標，可能是應用程式的邏輯座標）附近顯示。
    // owner 為應用程式視窗，可為 nullptr。
    void Show(const CandidateSnapshot& snap, const RECT& textRect, HWND owner);
    // 只更新內容，位置不變（視窗須已顯示）。
    void Update(const CandidateSnapshot& snap);
    void Hide();
    bool IsVisible() const;
    // 在 textRect 附近顯示一行提示，幾秒後自動消失。
    void ShowNotice(const std::wstring& text, const RECT& textRect, HWND owner);
    bool IsNotice() const { return !snap_.notice.empty(); }
    // 收掉提示：原本顯示著候選時恢復候選，否則隱藏。
    void DismissNotice();
    HWND hwnd() const { return hwnd_; }

    // 滑鼠點選候選時呼叫，參數為絕對位置。
    std::function<void(UINT)> onSelect;

    // DLL 卸載時取消註冊視窗類別。
    static void UnregisterClass();

    // UIA provider 用：目前的名稱（反白候選與位置）。
    std::wstring AccessibleName() const;

private:
    struct Theme {
        D2D1_COLOR_F background, text, secondaryText, highlight, highlightText, border;
        bool highContrast = false;
    };
    struct Item {
        D2D1_RECT_F box;    // 反白區（含編號與字）
        D2D1_POINT_2F label, text;
        UINT index;         // 絕對位置
    };

    bool EnsureWindow(HWND owner);
    bool EnsureDeviceResources();
    void ReleaseDeviceResources();
    void LoadTheme();
    void Layout();
    void Paint();
    void Reposition(const RECT& textRect, HWND owner);
    int HitTest(POINT pt) const;
    void NotifyChange(DWORD winEvent);

    static LRESULT CALLBACK WndProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp);
    LRESULT HandleMessage(UINT msg, WPARAM wp, LPARAM lp);

    HWND hwnd_ = nullptr;
    CandidateSnapshot snap_;
    Theme theme_{};
    float scale_ = 1.0f;
    SIZE size_{};  // 實體像素
    std::vector<Item> items_;
    D2D1_POINT_2F commentPos_{}, pagePos_{};
    D2D1_RECT_F footerLine_{};
    bool hasFooter_ = false;
    bool footerLineVisible_ = true;  // 沒有候選（只有模式標題與提示）時不畫頁尾的分隔線
    std::wstring pageText_;
    D2D1_POINT_2F noticePos_{};
    // 符號表的分頁列：前一個分頁、目前分頁（或標題）、下一個分頁。
    struct HeaderPart {
        std::wstring text;
        D2D1_POINT_2F pos;
        bool current;
    };
    std::vector<HeaderPart> header_;
    D2D1_RECT_F headerLine_{};
    CandidateSnapshot saved_;  // 顯示提示前的候選，提示收掉後恢復

    Microsoft::WRL::ComPtr<ID2D1Factory> d2d_;
    Microsoft::WRL::ComPtr<IDWriteFactory> dwrite_;
    Microsoft::WRL::ComPtr<ID2D1HwndRenderTarget> target_;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> brush_;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> textFormat_, labelFormat_, footerFormat_;
    float formatScale_ = 0.0f;
    float textScale_ = 1.0f;  // 協助工具的文字大小

    CandidateUia* uia_ = nullptr;
};

}  // namespace fc
