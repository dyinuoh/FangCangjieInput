// SPDX-License-Identifier: GPL-3.0-or-later
#include "TextService.h"

#include <inputscope.h>

#include <new>

#include "DisplayAttribute.h"
#include "EditSession.h"
#include "Globals.h"
#include "LangBarButton.h"
#include "Log.h"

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

namespace {

DWORD ModeToConversion(uint32_t mode) {
    return ((mode & FC_MODE_CHINESE) ? TF_CONVERSIONMODE_NATIVE : 0) |
           ((mode & FC_MODE_FULLWIDTH) ? TF_CONVERSIONMODE_FULLSHAPE : 0);
}

uint32_t ConversionToMode(DWORD conv) {
    return ((conv & TF_CONVERSIONMODE_NATIVE) ? FC_MODE_CHINESE : 0) |
           ((conv & TF_CONVERSIONMODE_FULLSHAPE) ? FC_MODE_FULLWIDTH : 0);
}

bool CtrlOrAltDown() {
    return (GetKeyState(VK_CONTROL) & 0x8000) || (GetKeyState(VK_MENU) & 0x8000);
}

bool CapsLockOn() { return (GetKeyState(VK_CAPITAL) & 0x0001) != 0; }

// 系統設定「關閉 Caps Lock：按 Shift 鍵」（HKCU\Keyboard Layout 的 Attributes 含 KLF_SHIFTLOCK）：
// 這時再按一次 Caps Lock 關不掉大寫鎖定，要補送 Shift。
bool ShiftTurnsOffCapsLock() {
    DWORD v = 0, size = sizeof(v);
    if (RegGetValueW(HKEY_CURRENT_USER, L"Keyboard Layout", L"Attributes", RRF_RT_REG_DWORD, nullptr, &v,
                     &size) != ERROR_SUCCESS)
        return false;
    return (v & KLF_SHIFTLOCK) != 0;
}

// 補送的按鍵帶這個標記（dwExtraInfo），方便除錯時辨認。
constexpr ULONG_PTR kFangCangInjected = 0x46434150;  // 'FCAP'

// {1713DD5A-68E7-4A5B-9AF6-592A595C778D}（InputScope.h 的 GUID_PROP_INPUTSCOPE）。
constexpr GUID kPropInputScope = {0x1713dd5a, 0x68e7, 0x4a5b, {0x9a, 0xf6, 0x59, 0x2a, 0x59, 0x5c, 0x77, 0x8d}};

// 欄位的 InputScope 是密碼類（不學習）。
bool IsPasswordField(TfEditCookie ec, ITfContext* ctx, ITfRange* range) {
    ComPtr<ITfReadOnlyProperty> prop;
    if (FAILED(ctx->GetAppProperty(kPropInputScope, &prop)) || !prop) return false;
    VARIANT v;
    VariantInit(&v);
    bool password = false;
    if (SUCCEEDED(prop->GetValue(ec, range, &v)) && v.vt == VT_UNKNOWN && v.punkVal) {
        ComPtr<ITfInputScope> scope;
        InputScope* scopes = nullptr;
        UINT count = 0;
        if (SUCCEEDED(v.punkVal->QueryInterface(IID_PPV_ARGS(&scope))) &&
            SUCCEEDED(scope->GetInputScopes(&scopes, &count)) && scopes) {
            for (UINT i = 0; i < count; ++i) {
                switch (scopes[i]) {
                case IS_PASSWORD:
                case IS_NUMERIC_PASSWORD:
                case IS_NUMERIC_PIN:
                case IS_ALPHANUMERIC_PIN:
                case IS_ALPHANUMERIC_PIN_SET:
                    password = true;
                    break;
                default:
                    break;
                }
            }
            CoTaskMemFree(scopes);
        }
    }
    VariantClear(&v);
    return password;
}

}  // namespace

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

namespace {
// 等第二下逗號的計時器（執行緒計時器，沒有視窗）：回呼時找回這個執行緒的文字服務。
thread_local TextService* t_commaTarget = nullptr;
}  // namespace

TextService::TextService() { DllAddRef(); }
TextService::~TextService() {
    StopCommaTimer();
    DllRelease();
}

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
    } else if (riid == IID_ITfCompartmentEventSink) {
        *ppv = static_cast<ITfCompartmentEventSink*>(this);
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
    panel_.onInsert = [this](const std::wstring& text) { InsertFromPanel(text); };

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
        for (ULONG i = 0; i < kDisplayAttributeCount && i < ARRAYSIZE(attrAtoms_); ++i)
            categoryMgr->RegisterGUID(*DisplayAttributeGuid(i), &attrAtoms_[i]);
    }

    // 詞庫載入失敗時仍然啟用，但不攔任何鍵，避免使用者無法打字。
    engine_ = CoreEngine::Create();
    speech_.Reload();
    ReloadToggleKey();
    ResetSpeechTracking();
    if (!engine_) Log(L"引擎未載入，輸入法將放行所有按鍵");

    candidateUi_ = new (std::nothrow) CandidateListUI(this, threadMgr_.Get());

    langBar_ = new (std::nothrow) LangBarButton(
        [this]() -> uint32_t {
            if (!engine_) return 0;
            const uint32_t special = engine_->SpecialMode();
            return engine_->Mode() | (engine_->SimplifiedEnabled() ? kLangBarSimplified : 0) |
                   (special == FC_SPECIAL_CONVERT ? kLangBarConvert : 0) |
                   (special == FC_SPECIAL_IDIOM ? kLangBarIdiom : 0);
        },
        [this]() { ToggleChinese(compositionContext_.Get()); },
        [this]() { return ModeMenuItems(); }, [this](POINT pt) { ShowModeMenu(pt); },
        [this](UINT id) { RunModeMenuCommand(id); });
    ComPtr<ITfLangBarItemMgr> langBarMgr;
    if (langBar_ && SUCCEEDED(threadMgr_.As(&langBarMgr)))
        langBarAdded_ = SUCCEEDED(langBarMgr->AddItem(langBar_));

    // 輸入法開啟，並把目前的中英／全半形寫進 compartment，讓系統與應用程式知道。
    SetCompartmentDword(GUID_COMPARTMENT_KEYBOARD_OPENCLOSE, TRUE);
    SyncModeToSystem();
    AdviseCompartment(GUID_COMPARTMENT_KEYBOARD_OPENCLOSE, &openCloseCookie_);
    AdviseCompartment(GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION, &conversionCookie_);
    return S_OK;
    FC_COM_GUARD_END(E_FAIL)
}

STDMETHODIMP TextService::Deactivate() {
    FC_COM_GUARD_BEGIN
    StopCommaTimer();
    CommitPending(/*allowAsync=*/false);
    composition_.Reset();
    compositionContext_.Reset();

    if (candidateUi_) {
        candidateUi_->Detach();
        candidateUi_->Release();
        candidateUi_ = nullptr;
    }
    if (langBar_) {
        ComPtr<ITfLangBarItemMgr> langBarMgr;
        if (langBarAdded_ && threadMgr_ && SUCCEEDED(threadMgr_.As(&langBarMgr)))
            langBarMgr->RemoveItem(langBar_);
        langBarAdded_ = false;
        langBar_->Detach();
        langBar_->Release();
        langBar_ = nullptr;
    }

    if (threadMgr_) {
        UnadviseCompartment(GUID_COMPARTMENT_KEYBOARD_OPENCLOSE, &openCloseCookie_);
        UnadviseCompartment(GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION, &conversionCookie_);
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
    panel_.Close();
    panel_.onInsert = nullptr;
    if (engine_) engine_->SaveJournal();  // 停用前把還沒寫出的學習記錄寫完
    engine_.reset();
    threadMgr_.Reset();
    clientId_ = TF_CLIENTID_NULL;
    shiftAlone_ = false;
    capsAlone_ = false;
    return S_OK;
    FC_COM_GUARD_END(S_OK)
}

// ---- ITfThreadMgrEventSink ----

STDMETHODIMP TextService::OnInitDocumentMgr(ITfDocumentMgr*) { return S_OK; }
STDMETHODIMP TextService::OnUninitDocumentMgr(ITfDocumentMgr*) { return S_OK; }

STDMETHODIMP TextService::OnSetFocus(ITfDocumentMgr*, ITfDocumentMgr*) {
    FC_COM_GUARD_BEGIN
    // 焦點換到別的文件：送出已選好的字，放棄打到一半的碼。
    CommitPending(/*allowAsync=*/true);
    if (engine_) {
        engine_->Reset();
        // 方倉助手可能改了選項或產生了新的使用者詞庫快照。
        engine_->SyncUserData();
        // 打繁出簡可能在別的程式或設定頁切換過：更新「中／简」圖示。
        if (langBar_) langBar_->Refresh();
    }
    speech_.Reload();
    ReloadToggleKey();
    ResetSpeechTracking();
    shiftAlone_ = false;
    capsAlone_ = false;
    return S_OK;
    FC_COM_GUARD_END(S_OK)
}

STDMETHODIMP TextService::OnPushContext(ITfContext*) { return S_OK; }
STDMETHODIMP TextService::OnPopContext(ITfContext*) { return S_OK; }

// ---- ITfKeyEventSink ----

STDMETHODIMP TextService::OnSetFocus(BOOL) { return S_OK; }

bool TextService::KeyboardOpen() const {
    DWORD open = TRUE;
    // 讀不到（尚未設定）視為開啟。
    if (GetCompartmentDword(GUID_COMPARTMENT_KEYBOARD_OPENCLOSE, &open) != S_OK) return true;
    return open != 0;
}

namespace {
// Ctrl+Alt+=（不含 Shift）：手動加詞。
// Ctrl+`：符號表開著時，請方倉助手開符號面板。
bool IsSymbolPanelKey(WPARAM vk) {
    return vk == VK_OEM_3 && (GetKeyState(VK_CONTROL) & 0x8000) && !(GetKeyState(VK_MENU) & 0x8000);
}

bool IsAddWordKey(WPARAM vk) {
    return vk == VK_OEM_PLUS && (GetKeyState(VK_CONTROL) & 0x8000) && (GetKeyState(VK_MENU) & 0x8000) &&
           !(GetKeyState(VK_SHIFT) & 0x8000);
}
}  // namespace

STDMETHODIMP TextService::OnTestKeyDown(ITfContext*, WPARAM wParam, LPARAM, BOOL* pfEaten) {
    if (!pfEaten) return E_INVALIDARG;
    *pfEaten = FALSE;
    FC_COM_GUARD_BEGIN
    if (engine_ && KeyboardOpen() && IsAddWordKey(wParam)) {
        *pfEaten = TRUE;
        return S_OK;
    }
    if (engine_ && KeyboardOpen() && IsSymbolPanelKey(wParam) && engine_->InSymbols()) {
        *pfEaten = TRUE;
        return S_OK;
    }
    // 切換發音的快捷鍵：中英文模式都有效。
    if (engine_ && speech_.IsHotkey(wParam)) {
        *pfEaten = TRUE;
        return S_OK;
    }
    if (wParam == VK_SHIFT) {
        shiftAlone_ = !capsToggle_ && !CtrlOrAltDown();
        capsAlone_ = false;
        return S_OK;
    }
    shiftAlone_ = false;
    if (wParam == VK_CAPITAL) {
        // 按下不吃掉（大寫鎖定在這之前就已經被系統切換了），放開時才決定。按住不放的自動重複也一樣。
        capsAlone_ = capsToggle_ && !CtrlOrAltDown() && !(GetKeyState(VK_SHIFT) & 0x8000);
        return S_OK;
    }
    capsAlone_ = false;
    FcKey key;
    if (engine_ && KeyboardOpen() && TranslateVirtualKey(wParam, &key)) {
        *pfEaten = engine_->TestKey(key) ? TRUE : FALSE;
        // 放行的鍵不會再進 OnKeyDown：聯想詞在這裡就收掉。
        if (!*pfEaten && engine_->IsAssociation()) {
            engine_->ProcessKey(key);
            if (candidateUi_) candidateUi_->End();
        }
    }
    return S_OK;
    FC_COM_GUARD_END(S_OK)
}

STDMETHODIMP TextService::OnKeyDown(ITfContext* pic, WPARAM wParam, LPARAM, BOOL* pfEaten) {
    if (!pfEaten) return E_INVALIDARG;
    *pfEaten = FALSE;
    FC_COM_GUARD_BEGIN
    // 手動加詞的提示：按任何鍵就收掉。
    if (candidateUi_ && candidateUi_->window().IsNotice()) candidateUi_->window().DismissNotice();
    if (engine_ && pic && KeyboardOpen() && IsAddWordKey(wParam)) {
        *pfEaten = TRUE;
        AddWord(pic);
        return S_OK;
    }
    if (engine_ && KeyboardOpen() && IsSymbolPanelKey(wParam) && engine_->InSymbols()) {
        *pfEaten = TRUE;
        OpenSymbolPanel();
        return S_OK;
    }
    if (engine_ && speech_.IsHotkey(wParam)) {
        *pfEaten = TRUE;
        speech_.Toggle();
        return S_OK;
    }
    if (wParam == VK_SHIFT) {
        shiftAlone_ = !capsToggle_ && !CtrlOrAltDown();
        capsAlone_ = false;
        return S_OK;
    }
    shiftAlone_ = false;
    if (wParam == VK_CAPITAL) {
        capsAlone_ = capsToggle_ && !CtrlOrAltDown() && !(GetKeyState(VK_SHIFT) & 0x8000);
        return S_OK;
    }
    capsAlone_ = false;
    FcKey key;
    if (!engine_ || !pic || !KeyboardOpen() || !TranslateVirtualKey(wParam, &key)) return S_OK;
    const uint32_t modeBefore = ModeToConversion(engine_->Mode());
    const bool hadAssociation = engine_->IsAssociation();
    const bool hadComma = engine_->CommaPending();
    if (!engine_->ProcessKey(key)) {
        // 等第二下逗號的「，」已在 ProcessKey 裡送出：先寫進文件，這個鍵再交給應用程式。
        if (hadComma) {
            StopCommaTimer();
            UpdateDocument(pic, /*allowAsync=*/false);
        } else if (hadAssociation && candidateUi_) {
            candidateUi_->End();
        }
        return S_OK;
    }
    *pfEaten = TRUE;

    HRESULT hr = UpdateDocument(pic);
    if (FAILED(hr)) LogF(L"更新組字區失敗 0x%08lX", static_cast<unsigned long>(hr));
    HandleModeEvent();
    if (engine_->CommaPending()) {
        StartCommaTimer();
    } else if (hadComma) {
        StopCommaTimer();
    }
    // Shift+空白切換了全半形。
    if (ModeToConversion(engine_->Mode()) != modeBefore) SyncModeToSystem();
    return S_OK;
    FC_COM_GUARD_END(S_OK)
}

STDMETHODIMP TextService::OnTestKeyUp(ITfContext*, WPARAM wParam, LPARAM, BOOL* pfEaten) {
    if (!pfEaten) return E_INVALIDARG;
    // 單按 Shift（或 Caps Lock）放開時要吃掉這個 key up，TSF 才會呼叫 OnKeyUp。
    *pfEaten = ((wParam == VK_SHIFT && shiftAlone_ && engine_ && KeyboardOpen()) ||
                (wParam == VK_CAPITAL && CapsToggleReady()))
                   ? TRUE
                   : FALSE;
    return S_OK;
}

STDMETHODIMP TextService::OnKeyUp(ITfContext* pic, WPARAM wParam, LPARAM, BOOL* pfEaten) {
    if (!pfEaten) return E_INVALIDARG;
    *pfEaten = FALSE;
    FC_COM_GUARD_BEGIN
    if (wParam == VK_SHIFT && shiftAlone_ && engine_ && KeyboardOpen()) {
        shiftAlone_ = false;
        ToggleChinese(pic);
        *pfEaten = TRUE;
    } else if (wParam == VK_CAPITAL && CapsToggleReady()) {
        capsAlone_ = false;
        RestoreCapsLock();
        ToggleChinese(pic);
        *pfEaten = TRUE;
    }
    if (wParam == VK_CAPITAL) capsAlone_ = false;
    return S_OK;
    FC_COM_GUARD_END(S_OK)
}

STDMETHODIMP TextService::OnPreservedKey(ITfContext*, REFGUID, BOOL* pfEaten) {
    if (pfEaten) *pfEaten = FALSE;
    return S_OK;
}

// ---- ITfCompositionSink ----

STDMETHODIMP TextService::OnCompositionTerminated(TfEditCookie ecWrite, ITfComposition* pComposition) {
    FC_COM_GUARD_BEGIN
    // 應用程式結束了組字（例如滑鼠點到別處）：組字區只留下已選好的字（去掉字根），重設引擎。
    std::wstring keep;
    if (engine_) {
        engine_->Flush();
        engine_->SaveJournal();
        keep = engine_->TakeCommit();
    }
    if (composition_ && pComposition == composition_.Get()) {
        ComPtr<ITfRange> range;
        if (SUCCEEDED(composition_->GetRange(&range)) && range) {
            range->SetText(ecWrite, 0, keep.c_str(), static_cast<LONG>(keep.size()));
            ComPtr<ITfProperty> attr;
            if (compositionContext_ && SUCCEEDED(compositionContext_->GetProperty(GUID_PROP_ATTRIBUTE, &attr)) && attr)
                attr->Clear(ecWrite, range.Get());
        }
        composition_.Reset();
        compositionContext_.Reset();
    }
    if (engine_) engine_->Reset();
    if (candidateUi_) candidateUi_->End();
    // 可能離開了格式轉換或成語快打模式：圖示換回來。
    if (langBar_) langBar_->Refresh();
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
    for (ULONG i = 0; i < kDisplayAttributeCount; ++i) {
        if (guid == *DisplayAttributeGuid(i)) {
            *ppInfo = new (std::nothrow) DisplayAttributeInfo(i);
            return *ppInfo ? S_OK : E_OUTOFMEMORY;
        }
    }
    return E_INVALIDARG;
}

// ---- ITfCompartmentEventSink ----

STDMETHODIMP TextService::OnChange(REFGUID rguid) {
    FC_COM_GUARD_BEGIN
    if (syncingMode_ || !engine_) return S_OK;
    if (rguid == GUID_COMPARTMENT_KEYBOARD_OPENCLOSE) {
        // 應用程式或系統關閉了輸入法：送出已選好的字，結束組字。
        if (!KeyboardOpen()) {
            CommitPending(/*allowAsync=*/true);
            engine_->Reset();
        }
    } else if (rguid == GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION) {
        DWORD conv = 0;
        if (GetCompartmentDword(rguid, &conv) == S_OK) {
            const uint32_t mode = ConversionToMode(conv);
            if (mode != engine_->Mode()) {
                const bool chineseChanged = ((mode ^ engine_->Mode()) & FC_MODE_CHINESE) != 0;
                engine_->SetMode(mode);
                if (chineseChanged)
                    speech_.Say(SpeechKind::Mode, (mode & FC_MODE_CHINESE) ? L"中文" : L"英文", false);
                if (compositionContext_) UpdateDocument(compositionContext_.Get());
                if (langBar_) langBar_->Refresh();
                HandleModeEvent();
            }
        }
    }
    return S_OK;
    FC_COM_GUARD_END(S_OK)
}

// ---- CandidateListOwner ----

void TextService::OnCandidateSelected(UINT index) {
    if (engine_ && engine_->SelectCandidate(index) && compositionContext_)
        UpdateDocument(compositionContext_.Get());
}

void TextService::OnCandidateHighlighted(UINT index) {
    if (engine_ && engine_->SetHighlight(index) && compositionContext_)
        UpdateDocument(compositionContext_.Get());
}

void TextService::OnCandidateAborted() {
    // 應用程式（UILess）要求取消：等同按 Esc。
    if (!engine_) return;
    FcKey esc{FC_KEY_ESCAPE, 0, 0};
    engine_->ProcessKey(esc);
    if (compositionContext_) {
        UpdateDocument(compositionContext_.Get());
    } else if (candidateUi_) {
        candidateUi_->End();
    }
}

// ---- 模式 ----

void TextService::ToggleChinese(ITfContext* ctx) {
    if (!engine_) return;
    engine_->SetMode(engine_->Mode() ^ FC_MODE_CHINESE);
    // 切到英文時，打到一半的碼會當英文送出。
    ITfContext* target = ctx ? ctx : compositionContext_.Get();
    if (target) UpdateDocument(target);
    SyncModeToSystem();
    // 切到英文時離開格式轉換或成語快打模式。
    HandleModeEvent();
    speech_.Say(SpeechKind::Mode, (engine_->Mode() & FC_MODE_CHINESE) ? L"中文" : L"英文", false);
}

void TextService::ToggleFullWidth() {
    if (!engine_) return;
    engine_->SetMode(engine_->Mode() ^ FC_MODE_FULLWIDTH);
    SyncModeToSystem();
}

void TextService::ReloadToggleKey() {
    capsToggle_ = ReadUserOption(L"ToggleKey", 0) == 1;
    if (!capsToggle_) capsAlone_ = false;
}

bool TextService::CapsToggleReady() const {
    // 大寫鎖定原本是開的、這一下把它關掉：照系統原本的行為，不切換中英。
    return capsToggle_ && capsAlone_ && engine_ && KeyboardOpen() && CapsLockOn();
}

void TextService::RestoreCapsLock() {
    // 整合測試：不真的送鍵，只記下補送了幾次（環境變數 FANGCANG_TEST_CAPS_RESTORE）。
    wchar_t buf[32];
    DWORD n = GetEnvironmentVariableW(L"FANGCANG_TEST_CAPS_RESTORE", buf, ARRAYSIZE(buf));
    if (n > 0 && n < ARRAYSIZE(buf)) {
        swprintf_s(buf, L"%lu", wcstoul(buf, nullptr, 10) + 1);
        SetEnvironmentVariableW(L"FANGCANG_TEST_CAPS_RESTORE", buf);
        return;
    }
    // 在應用程式自己的行程裡補送，以系統管理員身分執行的程式也有效。
    // 補送的 Caps Lock 按下時大寫鎖定已關，放開時 CapsToggleReady() 為假，不會再切換一次。
    const WORD vk = ShiftTurnsOffCapsLock() ? VK_LSHIFT : VK_CAPITAL;
    INPUT in[2] = {};
    for (INPUT& i : in) {
        i.type = INPUT_KEYBOARD;
        i.ki.wVk = vk;
        i.ki.wScan = static_cast<WORD>(MapVirtualKeyW(vk, MAPVK_VK_TO_VSC));
        i.ki.dwExtraInfo = kFangCangInjected;
    }
    in[1].ki.dwFlags = KEYEVENTF_KEYUP;
    if (SendInput(2, in, sizeof(INPUT)) != 2) LogF(L"補送 Caps Lock 失敗（錯誤 %lu）", GetLastError());
}

namespace {
enum ModeMenu : UINT {
    kMenuChinese = 1,
    kMenuFullWidth,
    kMenuSpeech,
    kMenuHelper,
    kMenuSpeechSettings,
    kMenuSymbolPanel,
    kMenuIdiom,
    kMenuSimplified,
    kMenuConvert
};

const wchar_t* HotkeyLabel(DWORD hotkey) {
    switch (hotkey) {
    case 1: return L"\tCtrl+Alt+'";
    case 2: return L"\tCtrl+Alt+;";
    case 3: return L"\tCtrl+Alt+/";
    case 4: return L"\tCtrl+Shift+F12";
    }
    return L"";
}
}  // namespace

std::vector<LangBarMenuItem> TextService::ModeMenuItems() {
    speech_.Reload();
    const uint32_t mode = engine_ ? engine_->Mode() : 0;
    std::vector<LangBarMenuItem> items;
    ReloadToggleKey();
    items.push_back({kMenuChinese, capsToggle_ ? L"中文\tCaps Lock" : L"中文\tShift", (mode & FC_MODE_CHINESE) != 0,
                     !engine_});
    items.push_back({kMenuFullWidth, L"全形\tShift+空白", (mode & FC_MODE_FULLWIDTH) != 0, !engine_});
    items.push_back({kMenuSpeech, std::wstring(L"打字發音") + HotkeyLabel(speech_.options().hotkey),
                     speech_.options().enabled, false});
    // 成語快打、格式轉換：功能開著時才列出（方倉助手的設定頁開關功能）。
    const uint32_t special = engine_ ? engine_->SpecialMode() : FC_SPECIAL_NONE;
    if (engine_ && engine_->IdiomEnabled())
        items.push_back({kMenuIdiom,
                         special == FC_SPECIAL_IDIOM ? L"結束成語快打\t連按兩下 ," : L"進入成語快打\t連按兩下 ,",
                         special == FC_SPECIAL_IDIOM, !(mode & FC_MODE_CHINESE)});
    if (engine_ && engine_->ConvertEnabled())
        items.push_back({kMenuConvert,
                         special == FC_SPECIAL_CONVERT ? L"結束格式轉換\t連按兩下 ." : L"進入格式轉換\t連按兩下 .",
                         special == FC_SPECIAL_CONVERT, !(mode & FC_MODE_CHINESE)});
    items.push_back({kMenuSimplified, L"打繁出簡", engine_ && engine_->SimplifiedEnabled(), !engine_});
    items.push_back({});
    items.push_back({kMenuSymbolPanel, L"符號面板…", false, !engine_});
    items.push_back({kMenuHelper, L"方倉助手（選項與使用者詞）…", false, false});
    items.push_back({kMenuSpeechSettings, L"發音設定…", false, false});
    return items;
}

// 目前有焦點的文件所在的視窗（選單的擁有者）。
HWND TextService::FocusedContextWindow() const {
    HWND wnd = nullptr;
    ComPtr<ITfDocumentMgr> doc;
    ComPtr<ITfContext> ctx;
    ComPtr<ITfContextView> view;
    if (threadMgr_ && SUCCEEDED(threadMgr_->GetFocus(&doc)) && doc && SUCCEEDED(doc->GetTop(&ctx)) && ctx &&
        SUCCEEDED(ctx->GetActiveView(&view)) && view)
        view->GetWnd(&wnd);
    if (!wnd) wnd = GetFocus();
    if (!wnd) {
        HWND fg = GetForegroundWindow();
        if (fg && GetWindowThreadProcessId(fg, nullptr) == GetCurrentThreadId()) wnd = fg;
    }
    return wnd;
}

void TextService::ShowModeMenu(POINT pt) {
    UINT cmd = 0;
    wchar_t test[16];
    if (GetEnvironmentVariableW(L"FANGCANG_TEST_MENU", test, ARRAYSIZE(test)) > 0) {
        cmd = static_cast<UINT>(_wtoi(test));  // 整合測試：不顯示選單，直接執行這一項
    } else {
        HMENU menu = CreatePopupMenu();
        if (!menu) return;
        for (const LangBarMenuItem& item : ModeMenuItems()) {
            if (item.id == 0) {
                AppendMenuW(menu, MF_SEPARATOR, 0, nullptr);
            } else {
                AppendMenuW(menu, MF_STRING | (item.checked ? MF_CHECKED : 0) | (item.grayed ? MF_GRAYED : 0), item.id,
                            item.text.c_str());
            }
        }
        // 選單的擁有者要是本執行緒的視窗：用文件所在的視窗；找不到時用一個看不見的暫時視窗。
        HWND owner = FocusedContextWindow();
        HWND temp = nullptr;
        if (!owner) {
            temp = CreateWindowExW(WS_EX_TOOLWINDOW, L"STATIC", L"", WS_POPUP, pt.x, pt.y, 0, 0, nullptr, nullptr,
                                   g_hInst, nullptr);
            owner = temp;
        }
        if (owner) {
            cmd = static_cast<UINT>(
                TrackPopupMenuEx(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, pt.x, pt.y, owner, nullptr));
            if (!cmd && GetLastError() != ERROR_SUCCESS) LogF(L"右鍵選單顯示失敗：%lu", GetLastError());
        } else {
            Log(L"右鍵選單找不到擁有者視窗");
        }
        if (temp) DestroyWindow(temp);
        DestroyMenu(menu);
    }
    RunModeMenuCommand(cmd);
}

void TextService::RunModeMenuCommand(UINT cmd) {
    switch (cmd) {
    case kMenuChinese: ToggleChinese(compositionContext_.Get()); break;
    case kMenuFullWidth: ToggleFullWidth(); break;
    case kMenuSpeech: speech_.Toggle(); break;
    case kMenuHelper: Speech::OpenHelper(false); break;
    case kMenuSpeechSettings: Speech::OpenHelper(true); break;
    case kMenuSymbolPanel: OpenSymbolPanel(); break;
    case kMenuIdiom: ToggleSpecialMode(FC_SPECIAL_IDIOM); break;
    case kMenuConvert: ToggleSpecialMode(FC_SPECIAL_CONVERT); break;
    case kMenuSimplified: ToggleSimplified(); break;
    default: break;
    }
}

// ---- 打繁出簡 ----

void TextService::ToggleSimplified() {
    if (!engine_) return;
    const bool on = !engine_->SimplifiedEnabled();
    engine_->SetSimplified(on);
    // 組字區裡的字立刻改用新的設定顯示（還沒送出的字照新設定送出）。
    if (compositionContext_ && engine_->IsComposing()) {
        HRESULT hr = UpdateDocument(compositionContext_.Get());
        if (FAILED(hr)) LogF(L"切換打繁出簡後更新組字區失敗 0x%08lX", static_cast<unsigned long>(hr));
    }
    if (langBar_) langBar_->Refresh();
    if (candidateUi_ && haveCaret_)
        candidateUi_->window().ShowNotice(on ? L"打繁出簡：開" : L"打繁出簡：關", lastCaret_, lastCaretWnd_);
    speech_.Say(SpeechKind::Mode, on ? L"打繁出簡開" : L"打繁出簡關", false);
}

// ---- 格式轉換與成語快打模式 ----

void TextService::ToggleSpecialMode(uint32_t mode) {
    if (!engine_) return;
    if (!engine_->ToggleSpecial(mode)) return;
    // 進入時組字區的字已送出；模式的標籤與候選視窗要顯示出來。
    ComPtr<ITfContext> ctx = compositionContext_ ? compositionContext_ : FocusedContext();
    if (ctx) {
        HRESULT hr = UpdateDocument(ctx.Get());
        if (FAILED(hr)) LogF(L"切換模式後更新組字區失敗 0x%08lX", static_cast<unsigned long>(hr));
    }
    HandleModeEvent();
}

void TextService::HandleModeEvent() {
    if (!engine_) return;
    const uint32_t ev = engine_->TakeModeEvent();
    if (ev == 0) return;
    const bool entered = (ev & 1) != 0;
    const bool convert = (ev >> 1) == FC_SPECIAL_CONVERT;
    const wchar_t* name = convert ? L"格式轉換" : L"成語快打";
    if (langBar_) langBar_->Refresh();
    // 提示約 2.5 秒（或按下一個鍵）後，恢復顯示模式的候選視窗。
    if (candidateUi_ && haveCaret_)
        candidateUi_->window().ShowNotice(std::wstring(name) + (entered ? L"：開始" : L"：結束"), lastCaret_,
                                          lastCaretWnd_);
    speech_.Say(SpeechKind::Mode, std::wstring(name) + (entered ? L"開始" : L"結束"), privateField_);
}

void TextService::StartCommaTimer() {
    t_commaTarget = this;
    // 比引擎的 0.5 秒稍長，確定時間到了。
    commaTimer_ = SetTimer(nullptr, commaTimer_, 550, &TextService::CommaTimerProc);
}

void TextService::StopCommaTimer() {
    if (commaTimer_) KillTimer(nullptr, commaTimer_);
    commaTimer_ = 0;
    if (t_commaTarget == this) t_commaTarget = nullptr;
}

void CALLBACK TextService::CommaTimerProc(HWND, UINT, UINT_PTR id, DWORD) {
    KillTimer(nullptr, id);
    TextService* ts = t_commaTarget;
    if (!ts || ts->commaTimer_ != id) return;
    ts->commaTimer_ = 0;
    ts->OnCommaTimer();
}

void TextService::OnCommaTimer() {
    if (!engine_) return;
    if (engine_->Tick()) {
        ComPtr<ITfContext> ctx = compositionContext_ ? compositionContext_ : FocusedContext();
        if (ctx) {
            HRESULT hr = UpdateDocument(ctx.Get());
            if (FAILED(hr)) LogF(L"送出等待中的逗號失敗 0x%08lX", static_cast<unsigned long>(hr));
        }
    } else if (engine_->CommaPending()) {
        StartCommaTimer();
    }
}

ComPtr<ITfContext> TextService::FocusedContext() const {
    ComPtr<ITfDocumentMgr> doc;
    ComPtr<ITfContext> ctx;
    if (threadMgr_ && SUCCEEDED(threadMgr_->GetFocus(&doc)) && doc) doc->GetTop(&ctx);
    return ctx;
}

void TextService::OpenSymbolPanel() {
    if (!engine_) return;
    // 面板放在候選視窗的位置（轉成實體像素）；沒有時用滑鼠游標。
    RECT rc{};
    if (haveCaret_) {
        POINT tl{lastCaret_.left, lastCaret_.top}, br{lastCaret_.right, lastCaret_.bottom};
        if (lastCaretWnd_) {
            LogicalToPhysicalPointForPerMonitorDPI(lastCaretWnd_, &tl);
            LogicalToPhysicalPointForPerMonitorDPI(lastCaretWnd_, &br);
        }
        rc = RECT{tl.x, tl.y, br.x, br.y};
    } else {
        POINT pt{};
        GetPhysicalCursorPos(&pt);
        rc = RECT{pt.x, pt.y, pt.x, pt.y + 16};
    }
    if (rc.right < rc.left) rc.right = rc.left;
    if (rc.bottom < rc.top) rc.bottom = rc.top;
    if (!panel_.Open(rc)) {
        if (candidateUi_ && haveCaret_) candidateUi_->window().ShowNotice(L"方倉助手沒在執行，無法開符號面板", lastCaret_, lastCaretWnd_);
        return;
    }
    // 符號表開著的話：保留，在這裡打的搜尋會同步到面板。
    if (compositionContext_) UpdateDocument(compositionContext_.Get());
}

void TextService::InsertFromPanel(const std::wstring& text) {
    if (!engine_ || !KeyboardOpen()) return;
    ComPtr<ITfContext> ctx = compositionContext_ ? compositionContext_ : FocusedContext();
    if (!ctx) return;
    if (!engine_->InsertSymbol(text)) return;
    HRESULT hr = UpdateDocument(ctx.Get());
    if (FAILED(hr)) LogF(L"送出符號面板的符號失敗 0x%08lX", static_cast<unsigned long>(hr));
}

void TextService::SyncModeToSystem() {
    if (engine_) {
        syncingMode_ = true;
        SetCompartmentDword(GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION, ModeToConversion(engine_->Mode()));
        syncingMode_ = false;
    }
    if (langBar_) langBar_->Refresh();
}

HRESULT TextService::GetCompartmentDword(REFGUID guid, DWORD* value) const {
    *value = 0;
    if (!threadMgr_) return E_UNEXPECTED;
    ComPtr<ITfCompartmentMgr> mgr;
    ComPtr<ITfCompartment> comp;
    HRESULT hr = threadMgr_.As(&mgr);
    if (SUCCEEDED(hr)) hr = mgr->GetCompartment(guid, &comp);
    if (FAILED(hr)) return hr;
    VARIANT v;
    VariantInit(&v);
    hr = comp->GetValue(&v);
    if (hr == S_OK && v.vt == VT_I4) {
        *value = static_cast<DWORD>(v.lVal);
        return S_OK;
    }
    VariantClear(&v);
    return S_FALSE;
}

HRESULT TextService::SetCompartmentDword(REFGUID guid, DWORD value) {
    if (!threadMgr_) return E_UNEXPECTED;
    ComPtr<ITfCompartmentMgr> mgr;
    ComPtr<ITfCompartment> comp;
    HRESULT hr = threadMgr_.As(&mgr);
    if (SUCCEEDED(hr)) hr = mgr->GetCompartment(guid, &comp);
    if (FAILED(hr)) return hr;
    VARIANT v;
    VariantInit(&v);
    v.vt = VT_I4;
    v.lVal = static_cast<LONG>(value);
    return comp->SetValue(clientId_, &v);
}

HRESULT TextService::AdviseCompartment(REFGUID guid, DWORD* cookie) {
    *cookie = TF_INVALID_COOKIE;
    ComPtr<ITfCompartmentMgr> mgr;
    ComPtr<ITfCompartment> comp;
    ComPtr<ITfSource> source;
    HRESULT hr = threadMgr_.As(&mgr);
    if (SUCCEEDED(hr)) hr = mgr->GetCompartment(guid, &comp);
    if (SUCCEEDED(hr)) hr = comp.As(&source);
    if (SUCCEEDED(hr))
        hr = source->AdviseSink(IID_ITfCompartmentEventSink, static_cast<ITfCompartmentEventSink*>(this), cookie);
    if (FAILED(hr)) *cookie = TF_INVALID_COOKIE;
    return hr;
}

void TextService::UnadviseCompartment(REFGUID guid, DWORD* cookie) {
    if (*cookie == TF_INVALID_COOKIE) return;
    ComPtr<ITfCompartmentMgr> mgr;
    ComPtr<ITfCompartment> comp;
    ComPtr<ITfSource> source;
    if (SUCCEEDED(threadMgr_.As(&mgr)) && SUCCEEDED(mgr->GetCompartment(guid, &comp)) &&
        SUCCEEDED(comp.As(&source)))
        source->UnadviseSink(*cookie);
    *cookie = TF_INVALID_COOKIE;
}

// ---- 組字區 ----

HRESULT TextService::UpdateDocument(ITfContext* ctx, bool allowAsync) {
    if (!engine_ || !ctx) return E_UNEXPECTED;
    engine_->SaveJournal();
    // 在要求 edit session 的這一刻取快照；非同步 session 晚點執行也用這份內容。
    const std::wstring commit = engine_->TakeCommit();
    const PreeditState preedit = engine_->PreeditDetail();
    const CandidateSnapshot snap = engine_->Candidates();
    const SpeechKind commitKind = TrackSpeech(commit, snap);
    // 符號面板：在這裡打的搜尋同步過去。
    if (panel_.IsOpen()) {
        const bool searching = snap.isSymbols() && snap.symbolTabs.size() == 1 &&
                               (snap.symbolTabs[0] == L"搜尋" || snap.symbolTabs[0] == L"碼位");
        if (searching) {
            panel_.SyncState(snap.symbolTabs[0], snap.items);
        } else {
            panel_.SyncState(L"", {});
        }
    }
    ComPtr<ITfContext> context(ctx);
    return EditSession::Run(
        ctx, clientId_, Self(),
        [this, context, commit, preedit, snap, commitKind](TfEditCookie ec) {
            // 非同步 session 執行時，組字可能已在別的文件裡；那就不動它。
            if (composition_ && compositionContext_.Get() != context.Get()) return S_OK;

            if (!commit.empty()) {
                HRESULT hr = composition_ ? S_OK : StartComposition(ec, context.Get());
                if (FAILED(hr) || !composition_) return FAILED(hr) ? hr : E_FAIL;
                hr = SetCompositionText(ec, commit, nullptr);
                EndComposition(ec);
                if (FAILED(hr)) return hr;
                // 這時已經知道是不是密碼欄（StartComposition 查過）。
                speech_.Say(commitKind, commit, privateField_);
            }
            if (!preedit.text.empty()) {
                if (!composition_) {
                    HRESULT hr = StartComposition(ec, context.Get());
                    if (FAILED(hr) || !composition_) return FAILED(hr) ? hr : E_FAIL;
                }
                HRESULT hr = SetCompositionText(ec, preedit.text, &preedit);
                UpdateCandidateUI(ec, context.Get(), snap, preedit.caret);
                return hr;
            }
            if (composition_) {
                // 組字清空（Esc 或退格到底）。
                SetCompositionText(ec, L"", nullptr);
                EndComposition(ec);
            }
            // 沒有組字區時仍可能有聯想詞。
            UpdateCandidateUI(ec, context.Get(), snap, 0);
            return S_OK;
        },
        allowAsync);
}

void TextService::ResetSpeechTracking() {
    lastChosen_.clear();
    lastCandCount_ = 0;
    lastFirstCand_.clear();
    lastHighlight_ = 0;
}

SpeechKind TextService::TrackSpeech(const std::wstring& commit, const CandidateSnapshot& snap) {
    const SpeechOptions& o = speech_.options();
    const std::wstring chosen = engine_ ? engine_->ChosenText() : std::wstring();
    // 送出的文字：沒有組字區（選字即送出）而只開了「選字時唸」時，當成選字來唸。
    SpeechKind commitKind = SpeechKind::Commit;
    if (!commit.empty() && !o.onCommit && o.onSelect && lastChosen_.empty()) commitKind = SpeechKind::Select;

    if (o.enabled) {
        // 組字區中新選的字：比較前後兩次已選字，唸中間變了的那段（改字、自動挑字修正都算）。
        if (commit.empty() && chosen != lastChosen_ && !chosen.empty()) {
            size_t p = 0;
            while (p < chosen.size() && p < lastChosen_.size() && chosen[p] == lastChosen_[p]) ++p;
            size_t q = 0;
            while (q < chosen.size() - p && q < lastChosen_.size() - p &&
                   chosen[chosen.size() - 1 - q] == lastChosen_[lastChosen_.size() - 1 - q])
                ++q;
            // 不要從代理對中間切開。
            if (p > 0 && IS_HIGH_SURROGATE(chosen[p - 1])) --p;
            if (q > 0 && IS_LOW_SURROGATE(chosen[chosen.size() - q])) --q;
            const std::wstring changed = chosen.substr(p, chosen.size() - p - q);
            if (!changed.empty()) speech_.Say(SpeechKind::Select, changed, privateField_);
        }
        // 候選游標移動：同一份清單，反白換了位置。
        if (!snap.empty() && snap.items.size() == lastCandCount_ && snap.items.front() == lastFirstCand_ &&
            snap.highlight != lastHighlight_ && snap.highlight < snap.items.size())
            speech_.Say(SpeechKind::Browse, snap.items[snap.highlight], privateField_);
    }

    lastChosen_ = chosen;
    lastCandCount_ = snap.items.size();
    lastFirstCand_ = snap.empty() ? std::wstring() : snap.items.front();
    lastHighlight_ = snap.highlight;
    return commitKind;
}

void TextService::CommitPending(bool allowAsync) {
    if (!engine_) return;
    engine_->Flush();
    engine_->SaveJournal();
    if (compositionContext_) {
        UpdateDocument(compositionContext_.Get(), allowAsync);
    } else {
        engine_->TakeCommit();  // 沒有組字區，沒有東西要送出。
    }
    if (candidateUi_) candidateUi_->End();
}

void TextService::UpdateCandidateUI(TfEditCookie ec, ITfContext* ctx, const CandidateSnapshot& snap,
                                    size_t caret) {
    if (!candidateUi_) return;
    if (!snap.shouldShow()) {
        candidateUi_->End();
        return;
    }
    // 候選視窗放在游標處：組字區中游標前後的一個字；沒有組字區時用文件的選取範圍。
    ComPtr<ITfRange> range;
    if (composition_) {
        ComPtr<ITfRange> whole;
        if (SUCCEEDED(composition_->GetRange(&whole)) && whole && SUCCEEDED(whole->Clone(&range)) && range) {
            LONG len = 0, moved = 0;
            ComPtr<ITfRange> probe;
            if (SUCCEEDED(whole->Clone(&probe)) && probe) {
                probe->Collapse(ec, TF_ANCHOR_START);
                probe->ShiftEnd(ec, LONG_MAX / 2, &len, nullptr);
            }
            const LONG c = static_cast<LONG>(caret);
            const LONG start = c < len ? c : (c > 0 ? c - 1 : 0);
            const LONG end = start < len ? start + 1 : start;
            range->Collapse(ec, TF_ANCHOR_START);
            range->ShiftEnd(ec, end, &moved, nullptr);
            range->ShiftStart(ec, start, &moved, nullptr);
        }
    } else {
        TF_SELECTION sel{};
        ULONG fetched = 0;
        if (SUCCEEDED(ctx->GetSelection(ec, TF_DEFAULT_SELECTION, 1, &sel, &fetched)) && fetched == 1) {
            range.Attach(sel.range);
        }
    }

    RECT rc{};
    HWND wnd = nullptr;
    bool haveRect = CaretRect(ec, ctx, range.Get(), &rc, &wnd);
    if (haveRect) {
        lastCaret_ = rc;
        lastCaretWnd_ = wnd;
        haveCaret_ = true;
    }
    if (!haveRect && !candidateUi_->IsShownByUs()) {
        POINT pt{};
        GetCursorPos(&pt);
        rc = RECT{pt.x, pt.y, pt.x, pt.y + 16};
        haveRect = true;
    }
    candidateUi_->Update(snap, ctx, haveRect ? &rc : nullptr, wnd);
}

bool TextService::CaretRect(TfEditCookie ec, ITfContext* ctx, ITfRange* range, RECT* rc, HWND* wnd) {
    bool haveRect = false;
    *wnd = nullptr;
    ComPtr<ITfContextView> view;
    if (SUCCEEDED(ctx->GetActiveView(&view)) && view) {
        BOOL clipped = FALSE;
        if (range && SUCCEEDED(view->GetTextExt(ec, range, rc, &clipped)) &&
            (rc->left | rc->top | rc->right | rc->bottom) != 0)
            haveRect = true;
        view->GetWnd(wnd);
    }
    if (!*wnd) *wnd = GetFocus();
    if (!haveRect) {
        // 應用程式還沒排版好（TS_E_NOLAYOUT）時，退而求其次用系統游標位置。
        GUITHREADINFO gti{sizeof(gti)};
        if (GetGUIThreadInfo(0, &gti) && gti.hwndCaret) {
            *rc = gti.rcCaret;
            MapWindowPoints(gti.hwndCaret, nullptr, reinterpret_cast<POINT*>(rc), 2);
            haveRect = true;
        }
    }
    return haveRect;
}

void TextService::AddWord(ITfContext* ctx) {
    if (!engine_) return;
    std::wstring word = engine_->ChosenText();
    RECT rc{};
    HWND wnd = nullptr;
    bool haveRect = false;
    const bool fromPreedit = !word.empty();
    EditSession::Run(
        ctx, clientId_, Self(),
        [&](TfEditCookie ec) -> HRESULT {
            ComPtr<ITfRange> range;
            if (composition_) {
                composition_->GetRange(&range);
            } else {
                TF_SELECTION sel{};
                ULONG fetched = 0;
                if (SUCCEEDED(ctx->GetSelection(ec, TF_DEFAULT_SELECTION, 1, &sel, &fetched)) && fetched == 1)
                    range.Attach(sel.range);
                // 選取的文字最多讀 16 個 UTF-16 單位（詞最長 8 字）。
                wchar_t buf[17];
                ULONG n = 0;
                if (!fromPreedit && range && SUCCEEDED(range->GetText(ec, 0, buf, 16, &n))) word.assign(buf, n);
            }
            haveRect = CaretRect(ec, ctx, range.Get(), &rc, &wnd);
            return S_OK;
        },
        /*allowAsync=*/false);

    std::wstring msg;
    switch (engine_->AddWord(word)) {
    case FC_ADD_WORD_ADDED:
        msg = L"已加入使用者詞「" + word + L"」";
        break;
    case FC_ADD_WORD_EXISTS:
        msg = L"詞庫裡已經有「" + word + L"」";
        break;
    case FC_ADD_WORD_PRIVATE:
        msg = L"密碼欄位不能加詞";
        break;
    case FC_ADD_WORD_SIMPLIFIED:
        msg = L"「" + word + L"」含有簡體字，請用繁體加詞";
        break;
    default:
        msg = word.empty() ? L"加詞：先選取 2～8 個中文字，再按 Ctrl+Alt+="
                           : L"「" + word + L"」不是 2～8 個中文字，無法加詞";
        break;
    }
    engine_->SaveJournal();
    if (!candidateUi_) return;
    if (!haveRect) {
        POINT pt{};
        GetCursorPos(&pt);
        rc = RECT{pt.x, pt.y, pt.x, pt.y + 16};
    }
    candidateUi_->window().ShowNotice(msg, rc, wnd);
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
    privateField_ = IsPasswordField(ec, ctx, range.Get());
    if (engine_) engine_->SetPrivate(privateField_);

    TF_SELECTION sel{};
    sel.range = range.Get();
    sel.style.ase = TF_AE_NONE;
    sel.style.fInterimChar = FALSE;
    ctx->SetSelection(ec, 1, &sel);
    return S_OK;
}

HRESULT TextService::SetCompositionText(TfEditCookie ec, const std::wstring& text,
                                        const PreeditState* preedit) {
    if (!composition_ || !compositionContext_) return E_UNEXPECTED;
    ComPtr<ITfRange> range;
    HRESULT hr = composition_->GetRange(&range);
    if (FAILED(hr) || !range) return FAILED(hr) ? hr : E_FAIL;

    hr = range->SetText(ec, 0, text.c_str(), static_cast<LONG>(text.size()));
    if (FAILED(hr)) return hr;

    // 從組字區開頭算起 [start, end) 的子範圍。
    auto subRange = [&](size_t start, size_t end) {
        ComPtr<ITfRange> r;
        LONG moved = 0;
        if (SUCCEEDED(range->Clone(&r)) && r) {
            r->Collapse(ec, TF_ANCHOR_START);
            r->ShiftEnd(ec, static_cast<LONG>(end), &moved, nullptr);
            r->ShiftStart(ec, static_cast<LONG>(start), &moved, nullptr);
        }
        return r;
    };

    ComPtr<ITfProperty> attr;
    if (SUCCEEDED(compositionContext_->GetProperty(GUID_PROP_ATTRIBUTE, &attr)) && attr) {
        attr->Clear(ec, range.Get());
        if (preedit && !text.empty()) {
            // 屬性相同的連續字元設成一段。
            const size_t n = preedit->attrs.size() < text.size() ? preedit->attrs.size() : text.size();
            size_t i = 0;
            while (i < n) {
                size_t j = i + 1;
                while (j < n && preedit->attrs[j] == preedit->attrs[i]) ++j;
                const uint8_t a = preedit->attrs[i];
                if (a < ARRAYSIZE(attrAtoms_) && attrAtoms_[a] != TF_INVALID_GUIDATOM) {
                    ComPtr<ITfRange> r = subRange(i, j);
                    VARIANT v;
                    VariantInit(&v);
                    v.vt = VT_I4;
                    v.lVal = static_cast<LONG>(attrAtoms_[a]);
                    if (r) attr->SetValue(ec, r.Get(), &v);
                }
                i = j;
            }
        }
    }

    // 游標：組字區中引擎指定的位置；送出時在尾端。
    const size_t caret = preedit ? (preedit->caret < text.size() ? preedit->caret : text.size()) : text.size();
    ComPtr<ITfRange> caretRange = subRange(caret, caret);
    if (caretRange) {
        TF_SELECTION sel{};
        sel.range = caretRange.Get();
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
