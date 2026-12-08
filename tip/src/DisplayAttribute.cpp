// SPDX-License-Identifier: GPL-3.0-or-later
#include "DisplayAttribute.h"

#include <new>

#include "Globals.h"

namespace fc {
namespace {

// 文字與背景顏色交給應用程式，只指定底線。
constexpr TF_DISPLAYATTRIBUTE kAttributes[kDisplayAttributeCount] = {
    // 輸入中的字根：虛線。
    {{TF_CT_NONE, 0}, {TF_CT_NONE, 0}, TF_LS_DOT, FALSE, {TF_CT_NONE, 0}, TF_ATTR_INPUT},
    // 已選好、還在組字區的字：實線。
    {{TF_CT_NONE, 0}, {TF_CT_NONE, 0}, TF_LS_SOLID, FALSE, {TF_CT_NONE, 0}, TF_ATTR_CONVERTED},
    // 正在改的字：粗實線。
    {{TF_CT_NONE, 0}, {TF_CT_NONE, 0}, TF_LS_SOLID, TRUE, {TF_CT_NONE, 0}, TF_ATTR_TARGET_CONVERTED},
};

constexpr const wchar_t* kDescriptions[kDisplayAttributeCount] = {
    L"方倉輸入法：輸入中",
    L"方倉輸入法：已選的字",
    L"方倉輸入法：正在改的字",
};

}  // namespace

const GUID* DisplayAttributeGuid(ULONG index) {
    switch (index) {
    case 0: return &GUID_FangCangDisplayAttributeInput;
    case 1: return &GUID_FangCangDisplayAttributeConverted;
    case 2: return &GUID_FangCangDisplayAttributeTarget;
    default: return nullptr;
    }
}

// ---- DisplayAttributeInfo ----

DisplayAttributeInfo::DisplayAttributeInfo(ULONG index)
    : index_(index < kDisplayAttributeCount ? index : 0) {
    DllAddRef();
}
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
    *pguid = *DisplayAttributeGuid(index_);
    return S_OK;
}

STDMETHODIMP DisplayAttributeInfo::GetDescription(BSTR* pbstrDesc) {
    if (!pbstrDesc) return E_INVALIDARG;
    *pbstrDesc = SysAllocString(kDescriptions[index_]);
    return *pbstrDesc ? S_OK : E_OUTOFMEMORY;
}

STDMETHODIMP DisplayAttributeInfo::GetAttributeInfo(TF_DISPLAYATTRIBUTE* pda) {
    if (!pda) return E_INVALIDARG;
    *pda = kAttributes[index_];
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
    while (fetched < ulCount && index_ < kDisplayAttributeCount) {
        auto* info = new (std::nothrow) DisplayAttributeInfo(index_);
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
    if (ulCount > kDisplayAttributeCount - index_) {
        index_ = kDisplayAttributeCount;
        return S_FALSE;
    }
    index_ += ulCount;
    return S_OK;
}

}  // namespace fc
