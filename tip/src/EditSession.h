// SPDX-License-Identifier: GPL-3.0-or-later
// 以 lambda 實作的 ITfEditSession：所有改動文件的動作都在這裡面做。
#pragma once

#include <windows.h>
#include <msctf.h>
#include <wrl/client.h>

#include <functional>
#include <new>

#include "Globals.h"

namespace fc {

class EditSession final : public ITfEditSession {
public:
    using Fn = std::function<HRESULT(TfEditCookie)>;

    // owner 在 session 執行前保持存活（非同步 session 可能晚一點才跑）。
    EditSession(IUnknown* owner, Fn fn) : owner_(owner), fn_(std::move(fn)) { DllAddRef(); }

    STDMETHODIMP QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_INVALIDARG;
        *ppv = nullptr;
        if (riid == IID_IUnknown || riid == IID_ITfEditSession) {
            *ppv = static_cast<ITfEditSession*>(this);
            AddRef();
            return S_OK;
        }
        return E_NOINTERFACE;
    }
    STDMETHODIMP_(ULONG) AddRef() override { return InterlockedIncrement(&ref_); }
    STDMETHODIMP_(ULONG) Release() override {
        ULONG r = InterlockedDecrement(&ref_);
        if (r == 0) delete this;
        return r;
    }

    STDMETHODIMP DoEditSession(TfEditCookie ec) override {
        try {
            return fn_ ? fn_(ec) : S_OK;
        } catch (...) {
            return E_FAIL;
        }
    }

    // 先要求同步 session；應用程式不允許時改為非同步。回傳 session 本身的結果。
    static HRESULT Run(ITfContext* ctx, TfClientId clientId, IUnknown* owner, Fn fn,
                       bool allowAsync = true) {
        if (!ctx) return E_INVALIDARG;
        EditSession* s = new (std::nothrow) EditSession(owner, std::move(fn));
        if (!s) return E_OUTOFMEMORY;
        HRESULT hrSession = E_FAIL;
        HRESULT hr = ctx->RequestEditSession(clientId, s, TF_ES_SYNC | TF_ES_READWRITE, &hrSession);
        if (SUCCEEDED(hr) && hrSession == TF_E_SYNCHRONOUS && allowAsync) {
            hr = ctx->RequestEditSession(clientId, s, TF_ES_ASYNCDONTCARE | TF_ES_READWRITE,
                                         &hrSession);
        }
        s->Release();
        return FAILED(hr) ? hr : hrSession;
    }

private:
    ~EditSession() { DllRelease(); }

    LONG ref_ = 1;
    Microsoft::WRL::ComPtr<IUnknown> owner_;
    Fn fn_;
};

}  // namespace fc
