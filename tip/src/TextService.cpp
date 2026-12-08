// SPDX-License-Identifier: GPL-3.0-or-later
#include "TextService.h"

#include <new>

#include "DisplayAttribute.h"
#include "EditSession.h"
#include "Globals.h"
#include "Log.h"
#include "Probe.h"

using Microsoft::WRL::ComPtr;

namespace fc {

// 所有 COM 方法都在這裡攔下 C++ 例外：DLL 跑在別人的行程裡，例外不可穿過 COM 邊界。
#define FC_COM_GUARD_BEGIN try {
#define FC_COM_GUARD_END(ret)                           \
    }                                                   \
    catch (...) {                                       \
        Log(L"例外已攔截：" __FUNCTIONW__);              \
        return ret;                                     \
    }

HRESULT TextService::CreateInstance(IUnknown* outer, REFIID riid, void** ppv) {
    if (!ppv) return E_INVALIDARG;
    *ppv = nullptr;
    if (outer) return CLASS_E_NOAGGREGATION;
    auto* ts = new (std::nothrow) TextService();
    if (!ts) return E_OUTOFMEMORY;
    HRESULT hr = ts->QueryInterface(riid, ppv);
    ts->Release();
    return hr;
}

TextService::TextService() { DllAddRef(); }
TextService::~TextService() { DllRelease(); }

// ---- IUnknown ----

STDMETHODIMP TextService::QueryInterface(REFIID riid, void** ppv) {
    if (!ppv) return E_INVALIDARG;
    *ppv = nullptr;
    if (riid == IID_IUnknown || riid == IID_ITfTextInputProcessor ||
        riid == IID_ITfTextInputProcessorEx) {
        *ppv = static_cast<ITfTextInputProcessorEx*>(this);
    } else if (riid == IID_ITfThreadMgrEventSink) {
        *ppv = static_cast<ITfThreadMgrEventSink*>(this);
    } else if (riid == IID_ITfKeyEventSink) {
        *ppv = static_cast<ITfKeyEventSink*>(this);
    } else if (riid == IID_ITfCompositionSink) {
        *ppv = static_cast<ITfCompositionSink*>(this);
    } else if (riid == IID_ITfDisplayAttributeProvider) {
        *ppv = static_cast<ITfDisplayAttributeProvider*>(this);
    } else {
        return E_NOINTERFACE;
    }
    AddRef();
    return S_OK;
}

STDMETHODIMP_(ULONG) TextService::AddRef() { return InterlockedIncrement(&ref_); }

STDMETHODIMP_(ULONG) TextService::Release() {
    ULONG r = InterlockedDecrement(&ref_);
    if (r == 0) delete this;
    return r;
}

// ---- ITfTextInputProcessor(Ex) ----

STDMETHODIMP TextService::Activate(ITfThreadMgr* ptim, TfClientId tid) {
    return ActivateEx(ptim, tid, 0);
}

STDMETHODIMP TextService::ActivateEx(ITfThreadMgr* ptim, TfClientId tid, DWORD) {
    FC_COM_GUARD_BEGIN
    if (!ptim) return E_INVALIDARG;
    threadMgr_ = ptim;
    clientId_ = tid;

    ComPtr<ITfSource> source;
    HRESULT hr = threadMgr_.As(&source);
    if (SUCCEEDED(hr))
        hr = source->AdviseSink(IID_ITfThreadMgrEventSink, static_cast<ITfThreadMgrEventSink*>(this),
                                &threadMgrSinkCookie_);
    if (FAILED(hr)) {
        LogF(L"AdviseSink(ThreadMgrEventSink) 失敗 0x%08lX", static_cast<unsigned long>(hr));
        threadMgrSinkCookie_ = TF_INVALID_COOKIE;
        Deactivate();
        return hr;
    }

    ComPtr<ITfKeystrokeMgr> keystrokeMgr;
    hr = threadMgr_.As(&keystrokeMgr);
    if (SUCCEEDED(hr))
        hr = keystrokeMgr->AdviseKeyEventSink(clientId_, static_cast<ITfKeyEventSink*>(this), TRUE);
    // TSF 只對已註冊的輸入法接受按鍵 sink（未註冊時回傳 E_INVALIDARG，例如整合測試）。
    // 失敗時仍完成啟用：收不到按鍵就等於不攔任何鍵，不影響應用程式。
    keySinkAdvised_ = SUCCEEDED(hr);
    if (!keySinkAdvised_) LogF(L"AdviseKeyEventSink 失敗 0x%08lX", static_cast<unsigned long>(hr));

    ComPtr<ITfCategoryMgr> categoryMgr;
    if (SUCCEEDED(CoCreateInstance(CLSID_TF_CategoryMgr, nullptr, CLSCTX_INPROC_SERVER,
                                   IID_PPV_ARGS(&categoryMgr)))) {
        categoryMgr->RegisterGUID(GUID_FangCangDisplayAttributeInput, &inputAttrAtom_);
    }

    // 詞庫載入失敗時仍然啟用，但不攔任何鍵，避免使用者無法打字。
    engine_ = CoreEngine::Create();
    if (!engine_) Log(L"引擎未載入，輸入法將放行所有按鍵");

    ProbeJournalWrite();
    return S_OK;
    FC_COM_GUARD_END(E_FAIL)
}

STDMETHODIMP TextService::Deactivate() {
    FC_COM_GUARD_BEGIN
    if (composition_) CancelComposition(/*allowAsync=*/false);
    composition_.Reset();
    compositionContext_.Reset();

    if (threadMgr_) {
        if (keySinkAdvised_) {
            ComPtr<ITfKeystrokeMgr> keystrokeMgr;
            if (SUCCEEDED(threadMgr_.As(&keystrokeMgr))) keystrokeMgr->UnadviseKeyEventSink(clientId_);
            keySinkAdvised_ = false;
        }
        if (threadMgrSinkCookie_ != TF_INVALID_COOKIE) {
            ComPtr<ITfSource> source;
            if (SUCCEEDED(threadMgr_.As(&source))) source->UnadviseSink(threadMgrSinkCookie_);
            threadMgrSinkCookie_ = TF_INVALID_COOKIE;
        }
    }
    engine_.reset();
    threadMgr_.Reset();
    clientId_ = TF_CLIENTID_NULL;
    return S_OK;
    FC_COM_GUARD_END(S_OK)
}

// ---- ITfThreadMgrEventSink ----

STDMETHODIMP TextService::OnInitDocumentMgr(ITfDocumentMgr*) { return S_OK; }
STDMETHODIMP TextService::OnUninitDocumentMgr(ITfDocumentMgr*) { return S_OK; }

STDMETHODIMP TextService::OnSetFocus(ITfDocumentMgr*, ITfDocumentMgr*) {
    FC_COM_GUARD_BEGIN
    // 焦點換到別的文件：放棄打到一半的碼。
    if (composition_) CancelComposition(/*allowAsync=*/true);
    if (engine_) engine_->Reset();
    return S_OK;
    FC_COM_GUARD_END(S_OK)
}

STDMETHODIMP TextService::OnPushContext(ITfContext*) { return S_OK; }
STDMETHODIMP TextService::OnPopContext(ITfContext*) { return S_OK; }

// ---- ITfKeyEventSink ----

STDMETHODIMP TextService::OnSetFocus(BOOL) { return S_OK; }

STDMETHODIMP TextService::OnTestKeyDown(ITfContext*, WPARAM wParam, LPARAM, BOOL* pfEaten) {
    if (!pfEaten) return E_INVALIDARG;
    *pfEaten = FALSE;
    FC_COM_GUARD_BEGIN
    FcKey key;
    if (engine_ && TranslateVirtualKey(wParam, &key)) *pfEaten = engine_->TestKey(key) ? TRUE : FALSE;
    return S_OK;
    FC_COM_GUARD_END(S_OK)
}

STDMETHODIMP TextService::OnKeyDown(ITfContext* pic, WPARAM wParam, LPARAM, BOOL* pfEaten) {
    if (!pfEaten) return E_INVALIDARG;
    *pfEaten = FALSE;
    FC_COM_GUARD_BEGIN
    FcKey key;
    if (!engine_ || !pic || !TranslateVirtualKey(wParam, &key)) return S_OK;
    if (!engine_->ProcessKey(key)) return S_OK;
    *pfEaten = TRUE;

    std::wstring commit = engine_->TakeCommit();
    std::wstring preedit = engine_->Preedit();
    HRESULT hr = UpdateDocument(pic, commit, preedit);
    if (FAILED(hr)) LogF(L"更新組字區失敗 0x%08lX", static_cast<unsigned long>(hr));
    return S_OK;
    FC_COM_GUARD_END(S_OK)
}

STDMETHODIMP TextService::OnTestKeyUp(ITfContext*, WPARAM, LPARAM, BOOL* pfEaten) {
    if (pfEaten) *pfEaten = FALSE;
    return S_OK;
}

STDMETHODIMP TextService::OnKeyUp(ITfContext*, WPARAM, LPARAM, BOOL* pfEaten) {
    if (pfEaten) *pfEaten = FALSE;
    return S_OK;
}

STDMETHODIMP TextService::OnPreservedKey(ITfContext*, REFGUID, BOOL* pfEaten) {
    if (pfEaten) *pfEaten = FALSE;
    return S_OK;
}

// ---- ITfCompositionSink ----

STDMETHODIMP TextService::OnCompositionTerminated(TfEditCookie ecWrite, ITfComposition* pComposition) {
    FC_COM_GUARD_BEGIN
    // 應用程式結束了組字（例如滑鼠點到別處）：清掉留在文件裡的字根，重設引擎。
    if (composition_ && pComposition == composition_.Get()) {
        ComPtr<ITfRange> range;
        if (SUCCEEDED(composition_->GetRange(&range)) && range) range->SetText(ecWrite, 0, L"", 0);
        composition_.Reset();
        compositionContext_.Reset();
    }
    if (engine_) engine_->Reset();
    return S_OK;
    FC_COM_GUARD_END(S_OK)
}

// ---- ITfDisplayAttributeProvider ----

STDMETHODIMP TextService::EnumDisplayAttributeInfo(IEnumTfDisplayAttributeInfo** ppEnum) {
    if (!ppEnum) return E_INVALIDARG;
    *ppEnum = new (std::nothrow) fc::EnumDisplayAttributeInfo();
    return *ppEnum ? S_OK : E_OUTOFMEMORY;
}

STDMETHODIMP TextService::GetDisplayAttributeInfo(REFGUID guid, ITfDisplayAttributeInfo** ppInfo) {
    if (!ppInfo) return E_INVALIDARG;
    *ppInfo = nullptr;
    if (guid != GUID_FangCangDisplayAttributeInput) return E_INVALIDARG;
    *ppInfo = new (std::nothrow) DisplayAttributeInfo();
    return *ppInfo ? S_OK : E_OUTOFMEMORY;
}

// ---- 組字區 ----

HRESULT TextService::UpdateDocument(ITfContext* ctx, const std::wstring& commit,
                                    const std::wstring& preedit) {
    ComPtr<ITfContext> context(ctx);
    return EditSession::Run(ctx, clientId_, Self(), [this, context, commit, preedit](TfEditCookie ec) {
        // 非同步 session 執行時，組字可能已在別的文件裡；那就不動它。
        if (composition_ && compositionContext_.Get() != context.Get()) return S_OK;

        if (!commit.empty()) {
            HRESULT hr = composition_ ? S_OK : StartComposition(ec, context.Get());
            if (FAILED(hr) || !composition_) return FAILED(hr) ? hr : E_FAIL;
            hr = SetCompositionText(ec, commit, /*inputAttribute=*/false);
            EndComposition(ec);
            if (FAILED(hr)) return hr;
        }
        if (!preedit.empty()) {
            if (!composition_) {
                HRESULT hr = StartComposition(ec, context.Get());
                if (FAILED(hr) || !composition_) return FAILED(hr) ? hr : E_FAIL;
            }
            return SetCompositionText(ec, preedit, /*inputAttribute=*/true);
        }
        if (composition_) {
            // 組字清空（Esc 或退格到底）。
            SetCompositionText(ec, L"", false);
            EndComposition(ec);
        }
        return S_OK;
    });
}

void TextService::CancelComposition(bool allowAsync) {
    ComPtr<ITfContext> context = compositionContext_;
    if (!context) return;
    EditSession::Run(
        context.Get(), clientId_, Self(),
        [this, context](TfEditCookie ec) {
            if (composition_ && compositionContext_.Get() == context.Get()) {
                SetCompositionText(ec, L"", false);
                EndComposition(ec);
            }
            return S_OK;
        },
        allowAsync);
}

HRESULT TextService::StartComposition(TfEditCookie ec, ITfContext* ctx) {
    ComPtr<ITfInsertAtSelection> insert;
    HRESULT hr = ctx->QueryInterface(IID_PPV_ARGS(&insert));
    if (FAILED(hr)) return hr;
    ComPtr<ITfRange> range;
    hr = insert->InsertTextAtSelection(ec, TF_IAS_QUERYONLY, nullptr, 0, &range);
    if (FAILED(hr) || !range) return FAILED(hr) ? hr : E_FAIL;

    ComPtr<ITfContextComposition> contextComposition;
    hr = ctx->QueryInterface(IID_PPV_ARGS(&contextComposition));
    if (FAILED(hr)) return hr;
    ComPtr<ITfComposition> composition;
    hr = contextComposition->StartComposition(ec, range.Get(), static_cast<ITfCompositionSink*>(this),
                                              &composition);
    if (FAILED(hr)) return hr;
    if (!composition) return E_FAIL;  // 應用程式拒絕組字。

    composition_ = composition;
    compositionContext_ = ctx;

    TF_SELECTION sel{};
    sel.range = range.Get();
    sel.style.ase = TF_AE_NONE;
    sel.style.fInterimChar = FALSE;
    ctx->SetSelection(ec, 1, &sel);
    return S_OK;
}

HRESULT TextService::SetCompositionText(TfEditCookie ec, const std::wstring& text,
                                        bool inputAttribute) {
    if (!composition_ || !compositionContext_) return E_UNEXPECTED;
    ComPtr<ITfRange> range;
    HRESULT hr = composition_->GetRange(&range);
    if (FAILED(hr) || !range) return FAILED(hr) ? hr : E_FAIL;

    hr = range->SetText(ec, 0, text.c_str(), static_cast<LONG>(text.size()));
    if (FAILED(hr)) return hr;

    ComPtr<ITfProperty> attr;
    if (SUCCEEDED(compositionContext_->GetProperty(GUID_PROP_ATTRIBUTE, &attr)) && attr) {
        if (inputAttribute && inputAttrAtom_ != TF_INVALID_GUIDATOM && !text.empty()) {
            VARIANT v;
            VariantInit(&v);
            v.vt = VT_I4;
            v.lVal = static_cast<LONG>(inputAttrAtom_);
            attr->SetValue(ec, range.Get(), &v);
        } else {
            attr->Clear(ec, range.Get());
        }
    }

    // 游標移到組字區尾端。
    ComPtr<ITfRange> caret;
    if (SUCCEEDED(range->Clone(&caret)) && caret) {
        caret->Collapse(ec, TF_ANCHOR_END);
        TF_SELECTION sel{};
        sel.range = caret.Get();
        sel.style.ase = TF_AE_NONE;
        sel.style.fInterimChar = FALSE;
        compositionContext_->SetSelection(ec, 1, &sel);
    }
    return S_OK;
}

void TextService::EndComposition(TfEditCookie ec) {
    if (composition_) composition_->EndComposition(ec);
    composition_.Reset();
    compositionContext_.Reset();
}

}  // namespace fc
