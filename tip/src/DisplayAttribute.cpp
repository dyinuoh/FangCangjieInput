// SPDX-License-Identifier: GPL-3.0-or-later
#include "DisplayAttribute.h"

#include <new>

#include "Globals.h"

namespace fc {
namespace {

// 輸入中：實線底線，文字與背景顏色交給應用程式。
constexpr TF_DISPLAYATTRIBUTE kInputAttribute = {
    {TF_CT_NONE, 0},  // crText
    {TF_CT_NONE, 0},  // crBk
    TF_LS_SOLID,      // lsStyle
    FALSE,            // fBoldLine
    {TF_CT_NONE, 0},  // crLine
    TF_ATTR_INPUT,    // bAttr
};

constexpr ULONG kAttributeCount = 1;

}  // namespace

// ---- DisplayAttributeInfo ----

DisplayAttributeInfo::DisplayAttributeInfo() { DllAddRef(); }
DisplayAttributeInfo::~DisplayAttributeInfo() { DllRelease(); }

STDMETHODIMP DisplayAttributeInfo::QueryInterface(REFIID riid, void** ppv) {
    if (!ppv) return E_INVALIDARG;
    *ppv = nullptr;
    if (riid == IID_IUnknown || riid == IID_ITfDisplayAttributeInfo) {
        *ppv = static_cast<ITfDisplayAttributeInfo*>(this);
        AddRef();
        return S_OK;
    }
    return E_NOINTERFACE;
}

STDMETHODIMP_(ULONG) DisplayAttributeInfo::AddRef() { return InterlockedIncrement(&ref_); }

STDMETHODIMP_(ULONG) DisplayAttributeInfo::Release() {
    ULONG r = InterlockedDecrement(&ref_);
    if (r == 0) delete this;
    return r;
}

STDMETHODIMP DisplayAttributeInfo::GetGUID(GUID* pguid) {
    if (!pguid) return E_INVALIDARG;
    *pguid = GUID_FangCangDisplayAttributeInput;
    return S_OK;
}

STDMETHODIMP DisplayAttributeInfo::GetDescription(BSTR* pbstrDesc) {
    if (!pbstrDesc) return E_INVALIDARG;
    *pbstrDesc = SysAllocString(L"方倉輸入法：輸入中");
    return *pbstrDesc ? S_OK : E_OUTOFMEMORY;
}

STDMETHODIMP DisplayAttributeInfo::GetAttributeInfo(TF_DISPLAYATTRIBUTE* pda) {
    if (!pda) return E_INVALIDARG;
    *pda = kInputAttribute;
    return S_OK;
}

STDMETHODIMP DisplayAttributeInfo::SetAttributeInfo(const TF_DISPLAYATTRIBUTE*) { return E_NOTIMPL; }

STDMETHODIMP DisplayAttributeInfo::Reset() { return S_OK; }

// ---- EnumDisplayAttributeInfo ----

EnumDisplayAttributeInfo::EnumDisplayAttributeInfo() { DllAddRef(); }
EnumDisplayAttributeInfo::~EnumDisplayAttributeInfo() { DllRelease(); }

STDMETHODIMP EnumDisplayAttributeInfo::QueryInterface(REFIID riid, void** ppv) {
    if (!ppv) return E_INVALIDARG;
    *ppv = nullptr;
    if (riid == IID_IUnknown || riid == IID_IEnumTfDisplayAttributeInfo) {
        *ppv = static_cast<IEnumTfDisplayAttributeInfo*>(this);
        AddRef();
        return S_OK;
    }
    return E_NOINTERFACE;
}

STDMETHODIMP_(ULONG) EnumDisplayAttributeInfo::AddRef() { return InterlockedIncrement(&ref_); }

STDMETHODIMP_(ULONG) EnumDisplayAttributeInfo::Release() {
    ULONG r = InterlockedDecrement(&ref_);
    if (r == 0) delete this;
    return r;
}

STDMETHODIMP EnumDisplayAttributeInfo::Clone(IEnumTfDisplayAttributeInfo** ppEnum) {
    if (!ppEnum) return E_INVALIDARG;
    auto* e = new (std::nothrow) EnumDisplayAttributeInfo();
    if (!e) {
        *ppEnum = nullptr;
        return E_OUTOFMEMORY;
    }
    e->index_ = index_;
    *ppEnum = e;
    return S_OK;
}

STDMETHODIMP EnumDisplayAttributeInfo::Next(ULONG ulCount, ITfDisplayAttributeInfo** rgInfo,
                                            ULONG* pcFetched) {
    if (pcFetched) *pcFetched = 0;
    if (ulCount == 0) return S_OK;
    if (!rgInfo) return E_INVALIDARG;
    ULONG fetched = 0;
    while (fetched < ulCount && index_ < kAttributeCount) {
        auto* info = new (std::nothrow) DisplayAttributeInfo();
        if (!info) break;
        rgInfo[fetched++] = info;
        ++index_;
    }
    if (pcFetched) *pcFetched = fetched;
    return fetched == ulCount ? S_OK : S_FALSE;
}

STDMETHODIMP EnumDisplayAttributeInfo::Reset() {
    index_ = 0;
    return S_OK;
}

STDMETHODIMP EnumDisplayAttributeInfo::Skip(ULONG ulCount) {
    if (ulCount > kAttributeCount - index_) {
        index_ = kAttributeCount;
        return S_FALSE;
    }
    index_ += ulCount;
    return S_OK;
}

}  // namespace fc
