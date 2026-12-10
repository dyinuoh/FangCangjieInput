// SPDX-License-Identifier: GPL-3.0-or-later
#include "CandidateListUI.h"

#include "Globals.h"

using Microsoft::WRL::ComPtr;

namespace fc {

CandidateListUI::CandidateListUI(CandidateListOwner* owner, ITfThreadMgr* threadMgr)
    : owner_(owner), threadMgr_(threadMgr) {
    DllAddRef();
    window_.onSelect = [this](UINT index) {
        if (owner_) owner_->OnCandidateSelected(index);
    };
}

CandidateListUI::~CandidateListUI() { DllRelease(); }

void CandidateListUI::Detach() {
    End();
    owner_ = nullptr;
    window_.onSelect = nullptr;
    threadMgr_.Reset();
    docMgr_.Reset();
}

ComPtr<ITfUIElementMgr> CandidateListUI::UIElementMgr() const {
    ComPtr<ITfUIElementMgr> mgr;
    if (threadMgr_) threadMgr_.As(&mgr);
    return mgr;
}

void CandidateListUI::Update(const CandidateSnapshot& snap, ITfContext* ctx, const RECT* textRect,
                             HWND ownerWnd) {
    if (!snap.shouldShow()) {
        End();
        return;
    }
    DWORD flags = 0;
    if (snap.items != snap_.items) flags |= TF_CLUIE_COUNT | TF_CLUIE_STRING | TF_CLUIE_PAGEINDEX;
    if (snap.highlight != snap_.highlight || flags) flags |= TF_CLUIE_SELECTION;
    if (snap.pageStart != snap_.pageStart || flags) flags |= TF_CLUIE_CURRENTPAGE;
    ComPtr<ITfDocumentMgr> dm;
    if (ctx) ctx->GetDocumentMgr(&dm);
    if (dm.Get() != docMgr_.Get()) {
        flags |= TF_CLUIE_DOCUMENTMGR;
        docMgr_ = dm;
    }
    updatedFlags_ |= flags;
    snap_ = snap;
    if (textRect) {
        lastRect_ = *textRect;
        haveRect_ = true;
    }
    if (ownerWnd) lastOwnerWnd_ = ownerWnd;

    ComPtr<ITfUIElementMgr> mgr = UIElementMgr();
    if (!begun_) {
        BOOL show = TRUE;
        if (mgr && SUCCEEDED(mgr->BeginUIElement(this, &show, &elementId_))) {
            begun_ = true;
            drawSelf_ = show != FALSE;
        } else {
            elementId_ = TF_INVALID_UIELEMENTID;
            drawSelf_ = true;
        }
        updatedFlags_ = TF_CLUIE_DOCUMENTMGR | TF_CLUIE_COUNT | TF_CLUIE_SELECTION | TF_CLUIE_STRING |
                        TF_CLUIE_PAGEINDEX | TF_CLUIE_CURRENTPAGE;
    } else if (mgr && elementId_ != TF_INVALID_UIELEMENTID) {
        mgr->UpdateUIElement(elementId_);
    }

    if (!drawSelf_) {
        window_.Hide();
    } else if (textRect || !window_.IsVisible()) {
        RECT rc = haveRect_ ? lastRect_ : RECT{};
        window_.Show(snap_, rc, lastOwnerWnd_);
    } else {
        window_.Update(snap_);
    }
}

void CandidateListUI::End() {
    if (begun_) {
        begun_ = false;
        if (ComPtr<ITfUIElementMgr> mgr = UIElementMgr(); mgr && elementId_ != TF_INVALID_UIELEMENTID)
            mgr->EndUIElement(elementId_);
        elementId_ = TF_INVALID_UIELEMENTID;
    }
    window_.Hide();
    snap_ = CandidateSnapshot();
    haveRect_ = false;
}

// ---- IUnknown ----

STDMETHODIMP CandidateListUI::QueryInterface(REFIID riid, void** ppv) {
    if (!ppv) return E_INVALIDARG;
    *ppv = nullptr;
    if (riid == IID_IUnknown || riid == IID_ITfUIElement || riid == IID_ITfCandidateListUIElement ||
        riid == IID_ITfCandidateListUIElementBehavior) {
        *ppv = static_cast<ITfCandidateListUIElementBehavior*>(this);
        AddRef();
        return S_OK;
    }
    return E_NOINTERFACE;
}

STDMETHODIMP_(ULONG) CandidateListUI::AddRef() { return InterlockedIncrement(&ref_); }

STDMETHODIMP_(ULONG) CandidateListUI::Release() {
    ULONG r = InterlockedDecrement(&ref_);
    if (r == 0) delete this;
    return r;
}

// ---- ITfUIElement ----

STDMETHODIMP CandidateListUI::GetDescription(BSTR* pbstrDescription) {
    if (!pbstrDescription) return E_INVALIDARG;
    *pbstrDescription = SysAllocString(L"方倉輸入法候選字");
    return *pbstrDescription ? S_OK : E_OUTOFMEMORY;
}

STDMETHODIMP CandidateListUI::GetGUID(GUID* pguid) {
    if (!pguid) return E_INVALIDARG;
    *pguid = GUID_FangCangCandidateUIElement;
    return S_OK;
}

STDMETHODIMP CandidateListUI::Show(BOOL bShow) {
    drawSelf_ = bShow != FALSE;
    if (!drawSelf_) {
        window_.Hide();
    } else if (snap_.shouldShow()) {
        window_.Show(snap_, lastRect_, lastOwnerWnd_);
    }
    return S_OK;
}

STDMETHODIMP CandidateListUI::IsShown(BOOL* pbShow) {
    if (!pbShow) return E_INVALIDARG;
    *pbShow = window_.IsVisible() ? TRUE : FALSE;
    return S_OK;
}

// ---- ITfCandidateListUIElement ----

STDMETHODIMP CandidateListUI::GetUpdatedFlags(DWORD* pdwFlags) {
    if (!pdwFlags) return E_INVALIDARG;
    *pdwFlags = updatedFlags_;
    updatedFlags_ = 0;
    return S_OK;
}

STDMETHODIMP CandidateListUI::GetDocumentMgr(ITfDocumentMgr** ppdim) {
    if (!ppdim) return E_INVALIDARG;
    *ppdim = docMgr_.Get();
    if (*ppdim) (*ppdim)->AddRef();
    return *ppdim ? S_OK : E_FAIL;
}

STDMETHODIMP CandidateListUI::GetCount(UINT* puCount) {
    if (!puCount) return E_INVALIDARG;
    *puCount = static_cast<UINT>(snap_.items.size());
    return S_OK;
}

STDMETHODIMP CandidateListUI::GetSelection(UINT* puIndex) {
    if (!puIndex) return E_INVALIDARG;
    *puIndex = snap_.highlight;
    return S_OK;
}

STDMETHODIMP CandidateListUI::GetString(UINT uIndex, BSTR* pstr) {
    if (!pstr) return E_INVALIDARG;
    *pstr = nullptr;
    if (uIndex >= snap_.items.size()) return E_INVALIDARG;
    *pstr = SysAllocStringLen(snap_.items[uIndex].c_str(), static_cast<UINT>(snap_.items[uIndex].size()));
    return *pstr ? S_OK : E_OUTOFMEMORY;
}

STDMETHODIMP CandidateListUI::GetPageIndex(UINT* pIndex, UINT uSize, UINT* puPageCnt) {
    if (!puPageCnt) return E_INVALIDARG;
    const UINT pages = snap_.empty() ? 0 : snap_.pageCount();
    *puPageCnt = pages;
    if (pIndex) {
        for (UINT i = 0; i < pages && i < uSize; ++i) pIndex[i] = i * snap_.pageSize;
    }
    return S_OK;
}

STDMETHODIMP CandidateListUI::SetPageIndex(UINT*, UINT) { return E_NOTIMPL; }

STDMETHODIMP CandidateListUI::GetCurrentPage(UINT* puPage) {
    if (!puPage) return E_INVALIDARG;
    *puPage = snap_.pageSize ? snap_.pageStart / snap_.pageSize : 0;
    return S_OK;
}

// ---- ITfCandidateListUIElementBehavior ----

STDMETHODIMP CandidateListUI::SetSelection(UINT nIndex) {
    if (nIndex >= snap_.items.size()) return E_INVALIDARG;
    if (owner_) owner_->OnCandidateHighlighted(nIndex);
    return S_OK;
}

STDMETHODIMP CandidateListUI::Finalize() {
    if (snap_.empty()) return E_FAIL;
    if (owner_) owner_->OnCandidateSelected(snap_.highlight);
    return S_OK;
}

STDMETHODIMP CandidateListUI::Abort() {
    if (owner_) owner_->OnCandidateAborted();
    return S_OK;
}

}  // namespace fc
