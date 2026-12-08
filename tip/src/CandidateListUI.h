// SPDX-License-Identifier: GPL-3.0-or-later
// 候選清單的 TSF UI element。
//
// 每次要顯示候選時先 BeginUIElement：一般程式回答「由輸入法自己畫」，就顯示候選視窗；
// 全螢幕遊戲等 UILess 程式回答「我自己畫」，就只透過 ITfCandidateListUIElement 提供資料，
// 並經 ITfCandidateListUIElementBehavior 接受程式的選字、送出、取消。
#pragma once

#include <windows.h>
#include <msctf.h>
#include <wrl/client.h>

#include "CandidateWindow.h"
#include "CoreEngine.h"

namespace fc {

// 候選清單事件的接收者（TextService 實作）。
class CandidateListOwner {
public:
    virtual void OnCandidateSelected(UINT index) = 0;  // 選定並送出
    virtual void OnCandidateHighlighted(UINT index) = 0;
    virtual void OnCandidateAborted() = 0;

protected:
    ~CandidateListOwner() = default;
};

class CandidateListUI final : public ITfCandidateListUIElementBehavior {
public:
    CandidateListUI(CandidateListOwner* owner, ITfThreadMgr* threadMgr);

    // 更新內容；snap 為空時結束 UI element。textRect 為 nullptr 時維持原位置。
    void Update(const CandidateSnapshot& snap, ITfContext* ctx, const RECT* textRect, HWND ownerWnd);
    void End();
    // TextService 停用前呼叫，之後不再回呼 owner。
    void Detach();

    bool IsShownByUs() const { return window_.IsVisible(); }
    CandidateWindow& window() { return window_; }

    // IUnknown
    STDMETHODIMP QueryInterface(REFIID riid, void** ppv) override;
    STDMETHODIMP_(ULONG) AddRef() override;
    STDMETHODIMP_(ULONG) Release() override;

    // ITfUIElement
    STDMETHODIMP GetDescription(BSTR* pbstrDescription) override;
    STDMETHODIMP GetGUID(GUID* pguid) override;
    STDMETHODIMP Show(BOOL bShow) override;
    STDMETHODIMP IsShown(BOOL* pbShow) override;

    // ITfCandidateListUIElement
    STDMETHODIMP GetUpdatedFlags(DWORD* pdwFlags) override;
    STDMETHODIMP GetDocumentMgr(ITfDocumentMgr** ppdim) override;
    STDMETHODIMP GetCount(UINT* puCount) override;
    STDMETHODIMP GetSelection(UINT* puIndex) override;
    STDMETHODIMP GetString(UINT uIndex, BSTR* pstr) override;
    STDMETHODIMP GetPageIndex(UINT* pIndex, UINT uSize, UINT* puPageCnt) override;
    STDMETHODIMP SetPageIndex(UINT* pIndex, UINT uPageCnt) override;
    STDMETHODIMP GetCurrentPage(UINT* puPage) override;

    // ITfCandidateListUIElementBehavior
    STDMETHODIMP SetSelection(UINT nIndex) override;
    STDMETHODIMP Finalize() override;
    STDMETHODIMP Abort() override;

private:
    ~CandidateListUI();
    Microsoft::WRL::ComPtr<ITfUIElementMgr> UIElementMgr() const;

    LONG ref_ = 1;
    CandidateListOwner* owner_;
    Microsoft::WRL::ComPtr<ITfThreadMgr> threadMgr_;
    Microsoft::WRL::ComPtr<ITfDocumentMgr> docMgr_;
    DWORD elementId_ = TF_INVALID_UIELEMENTID;
    bool begun_ = false;
    bool drawSelf_ = true;  // 應用程式是否要我們自己畫
    DWORD updatedFlags_ = 0;
    CandidateSnapshot snap_;
    RECT lastRect_{};
    bool haveRect_ = false;
    HWND lastOwnerWnd_ = nullptr;
    CandidateWindow window_;
};

}  // namespace fc
