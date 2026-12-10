// SPDX-License-Identifier: GPL-3.0-or-later
// 工作列輸入指示器上的「中／英」模式按鈕（GUID_LBI_INPUTMODE）。點一下切換中英，按右鍵開選單。
#pragma once

#include <windows.h>
#include <msctf.h>
#include <wrl/client.h>

#include <cstdint>
#include <functional>
#include <string>
#include <vector>

namespace fc {

// getMode 回傳值中，FC_MODE_* 以外的旗標：打繁出簡開著（圖示顯示「简」）。
constexpr uint32_t kLangBarSimplified = 0x100;
// 格式轉換模式（圖示「數」）、成語快打模式（圖示「成」）。
constexpr uint32_t kLangBarConvert = 0x200;
constexpr uint32_t kLangBarIdiom = 0x400;

// 右鍵選單的一項；id 為 0 表示分隔線。
struct LangBarMenuItem {
    UINT id = 0;
    std::wstring text;
    bool checked = false;
    bool grayed = false;
};

class LangBarButton final : public ITfLangBarItemButton, public ITfSource {
public:
    // getMode 回傳 FC_MODE_* 組合；onClick 在使用者點按鈕時呼叫。
    // 右鍵選單：menuItems 列出項目，onMenu 在按右鍵時自己顯示選單（螢幕座標），
    // onSelect 在系統代為顯示的選單（InitMenu）選了某一項時呼叫。
    LangBarButton(std::function<uint32_t()> getMode, std::function<void()> onClick,
                  std::function<std::vector<LangBarMenuItem>()> menuItems, std::function<void(POINT)> onMenu,
                  std::function<void(UINT)> onSelect);

    // 模式改變後呼叫，請 TSF 重新取圖示與文字。
    void Refresh();
    // 停用前呼叫，之後不再回呼。
    void Detach();

    // IUnknown
    STDMETHODIMP QueryInterface(REFIID riid, void** ppv) override;
    STDMETHODIMP_(ULONG) AddRef() override;
    STDMETHODIMP_(ULONG) Release() override;

    // ITfLangBarItem
    STDMETHODIMP GetInfo(TF_LANGBARITEMINFO* pInfo) override;
    STDMETHODIMP GetStatus(DWORD* pdwStatus) override;
    STDMETHODIMP Show(BOOL fShow) override;
    STDMETHODIMP GetTooltipString(BSTR* pbstrToolTip) override;

    // ITfLangBarItemButton
    STDMETHODIMP OnClick(TfLBIClick click, POINT pt, const RECT* prcArea) override;
    STDMETHODIMP InitMenu(ITfMenu* pMenu) override;
    STDMETHODIMP OnMenuSelect(UINT wID) override;
    STDMETHODIMP GetIcon(HICON* phIcon) override;
    STDMETHODIMP GetText(BSTR* pbstrText) override;

    // ITfSource
    STDMETHODIMP AdviseSink(REFIID riid, IUnknown* punk, DWORD* pdwCookie) override;
    STDMETHODIMP UnadviseSink(DWORD dwCookie) override;

private:
    ~LangBarButton();
    bool Chinese() const;
    bool Simplified() const;

    LONG ref_ = 1;
    std::function<uint32_t()> getMode_;
    std::function<void()> onClick_;
    std::function<std::vector<LangBarMenuItem>()> menuItems_;
    std::function<void(POINT)> onMenu_;
    std::function<void(UINT)> onSelect_;
    Microsoft::WRL::ComPtr<ITfLangBarItemSink> sink_;
};

}  // namespace fc
