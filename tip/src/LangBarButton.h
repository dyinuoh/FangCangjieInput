// SPDX-License-Identifier: GPL-3.0-or-later
// 工作列輸入指示器上的「中／英」模式按鈕（GUID_LBI_INPUTMODE）。點一下切換中英，按右鍵開選單。
#pragma once

#include <windows.h>
#include <msctf.h>
#include <wrl/client.h>

#include <functional>

namespace fc {

class LangBarButton final : public ITfLangBarItemButton, public ITfSource {
public:
    // getMode 回傳 FC_MODE_* 組合；onClick 在使用者點按鈕時呼叫；onMenu 在按右鍵時呼叫（螢幕座標）。
    LangBarButton(std::function<uint32_t()> getMode, std::function<void()> onClick,
                  std::function<void(POINT)> onMenu);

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

    LONG ref_ = 1;
    std::function<uint32_t()> getMode_;
    std::function<void()> onClick_;
    std::function<void(POINT)> onMenu_;
    Microsoft::WRL::ComPtr<ITfLangBarItemSink> sink_;
};

}  // namespace fc
