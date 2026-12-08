// SPDX-License-Identifier: GPL-3.0-or-later
// 組字區的顯示屬性（底線），讓應用程式知道怎麼畫組字區的文字：
// 0 輸入中的字根（虛線）、1 已選好的字（實線）、2 正在改的字（粗實線）。
#pragma once

#include <windows.h>
#include <msctf.h>

namespace fc {

inline constexpr ULONG kDisplayAttributeCount = 3;

// 第 index 個顯示屬性的 GUID；index 超出範圍時回傳 nullptr。
const GUID* DisplayAttributeGuid(ULONG index);

class DisplayAttributeInfo final : public ITfDisplayAttributeInfo {
public:
    explicit DisplayAttributeInfo(ULONG index);

    STDMETHODIMP QueryInterface(REFIID riid, void** ppv) override;
    STDMETHODIMP_(ULONG) AddRef() override;
    STDMETHODIMP_(ULONG) Release() override;

    STDMETHODIMP GetGUID(GUID* pguid) override;
    STDMETHODIMP GetDescription(BSTR* pbstrDesc) override;
    STDMETHODIMP GetAttributeInfo(TF_DISPLAYATTRIBUTE* pda) override;
    STDMETHODIMP SetAttributeInfo(const TF_DISPLAYATTRIBUTE* pda) override;
    STDMETHODIMP Reset() override;

private:
    ~DisplayAttributeInfo();
    LONG ref_ = 1;
    ULONG index_;
};

class EnumDisplayAttributeInfo final : public IEnumTfDisplayAttributeInfo {
public:
    EnumDisplayAttributeInfo();

    STDMETHODIMP QueryInterface(REFIID riid, void** ppv) override;
    STDMETHODIMP_(ULONG) AddRef() override;
    STDMETHODIMP_(ULONG) Release() override;

    STDMETHODIMP Clone(IEnumTfDisplayAttributeInfo** ppEnum) override;
    STDMETHODIMP Next(ULONG ulCount, ITfDisplayAttributeInfo** rgInfo, ULONG* pcFetched) override;
    STDMETHODIMP Reset() override;
    STDMETHODIMP Skip(ULONG ulCount) override;

private:
    ~EnumDisplayAttributeInfo();
    LONG ref_ = 1;
    ULONG index_ = 0;
};

}  // namespace fc
