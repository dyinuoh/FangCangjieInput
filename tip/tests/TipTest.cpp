// SPDX-License-Identifier: GPL-3.0-or-later
// FangCang.dll 的整合測試，不需要註冊輸入法、不需要系統管理員權限。
//
// 1. 從測試程式旁載入 FangCang.dll，經類別工廠建立文字服務，檢查各介面。
// 2. 在本執行緒啟用 TSF，以測試自己的 ITextStoreACP 建立一份文件，把文字服務
//    直接啟用在這個執行緒上，再呼叫它的 ITfKeyEventSink 送按鍵，檢查文件內容。
//    這走的是真正的 TSF edit session 與 composition 流程；只有「TSF 把鍵送給
//    輸入法」這一步沒有測到（那需要先註冊輸入法）。
#include <windows.h>
#include <msctf.h>
#include <textstor.h>
#include <wrl/client.h>

#include <cstdio>
#include <string>

using Microsoft::WRL::ComPtr;

namespace {

// 與 tip/src/Globals.h 相同。
constexpr CLSID CLSID_FangCang = {
    0x12eaa442, 0xce24, 0x4757, {0x8e, 0x2a, 0x37, 0xf5, 0xaa, 0xad, 0x94, 0x81}};
constexpr GUID GUID_AttrInput = {
    0xea18fc01, 0x082c, 0x4253, {0x92, 0x99, 0x86, 0x7f, 0xbd, 0xd1, 0x2e, 0x75}};

int g_failures = 0;

void Check(bool ok, const char* what) {
    std::printf("[%s] %s\n", ok ? "PASS" : "FAIL", what);
    if (!ok) ++g_failures;
}

std::string Utf8(const std::wstring& w) {
    if (w.empty()) return {};
    int n = WideCharToMultiByte(CP_UTF8, 0, w.data(), static_cast<int>(w.size()), nullptr, 0,
                                nullptr, nullptr);
    std::string s(n, '\0');
    WideCharToMultiByte(CP_UTF8, 0, w.data(), static_cast<int>(w.size()), s.data(), n, nullptr,
                        nullptr);
    return s;
}

// 把 DLL 的 OutputDebugString 訊息印到主控台，方便看失敗原因。
LONG CALLBACK ShowDebugStrings(EXCEPTION_POINTERS* info) {
    const EXCEPTION_RECORD* r = info->ExceptionRecord;
    if (r->ExceptionCode == 0x4001000A /* DBG_PRINTEXCEPTION_WIDE_C */ && r->NumberParameters >= 2) {
        const wchar_t* msg = reinterpret_cast<const wchar_t*>(r->ExceptionInformation[1]);
        std::printf("       %s", Utf8(msg ? msg : L"").c_str());
        return EXCEPTION_CONTINUE_EXECUTION;
    }
    return EXCEPTION_CONTINUE_SEARCH;
}

// 最小的純文字 TSF 文件：一段文字加一個選取範圍。
class TextStore final : public ITextStoreACP {
public:
    std::wstring text;
    LONG selStart = 0, selEnd = 0;

    STDMETHODIMP QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_INVALIDARG;
        *ppv = nullptr;
        if (riid == IID_IUnknown || riid == IID_ITextStoreACP) {
            *ppv = static_cast<ITextStoreACP*>(this);
            AddRef();
            return S_OK;
        }
        return E_NOINTERFACE;
    }
    STDMETHODIMP_(ULONG) AddRef() override { return ++ref_; }
    STDMETHODIMP_(ULONG) Release() override {
        ULONG r = --ref_;
        if (r == 0) delete this;
        return r;
    }

    STDMETHODIMP AdviseSink(REFIID riid, IUnknown* punk, DWORD) override {
        if (riid != IID_ITextStoreACPSink) return E_INVALIDARG;
        return punk->QueryInterface(IID_PPV_ARGS(&sink_));
    }
    STDMETHODIMP UnadviseSink(IUnknown*) override {
        sink_.Reset();
        return S_OK;
    }

    STDMETHODIMP RequestLock(DWORD dwLockFlags, HRESULT* phrSession) override {
        if (!sink_ || !phrSession) return E_UNEXPECTED;
        if (lock_) {
            if (dwLockFlags & TS_LF_SYNC) {
                *phrSession = TS_E_SYNCHRONOUS;
                return S_OK;
            }
            pending_ = dwLockFlags & TS_LF_READWRITE;
            *phrSession = TS_S_ASYNC;
            return S_OK;
        }
        lock_ = dwLockFlags & TS_LF_READWRITE;
        *phrSession = sink_->OnLockGranted(lock_);
        lock_ = 0;
        while (pending_) {
            lock_ = pending_;
            pending_ = 0;
            sink_->OnLockGranted(lock_);
            lock_ = 0;
        }
        return S_OK;
    }

    STDMETHODIMP GetStatus(TS_STATUS* pdcs) override {
        pdcs->dwDynamicFlags = 0;
        pdcs->dwStaticFlags = TS_SS_NOHIDDENTEXT;
        return S_OK;
    }
    STDMETHODIMP QueryInsert(LONG s, LONG e, ULONG, LONG* rs, LONG* re) override {
        *rs = s;
        *re = e;
        return S_OK;
    }
    STDMETHODIMP GetSelection(ULONG ulIndex, ULONG, TS_SELECTION_ACP* sel, ULONG* fetched) override {
        if (ulIndex != 0 && ulIndex != TS_DEFAULT_SELECTION) return E_INVALIDARG;
        sel->acpStart = selStart;
        sel->acpEnd = selEnd;
        sel->style.ase = TS_AE_END;
        sel->style.fInterimChar = FALSE;
        *fetched = 1;
        return S_OK;
    }
    STDMETHODIMP SetSelection(ULONG count, const TS_SELECTION_ACP* sel) override {
        if (count < 1) return E_INVALIDARG;
        selStart = sel->acpStart;
        selEnd = sel->acpEnd;
        return S_OK;
    }
    STDMETHODIMP GetText(LONG acpStart, LONG acpEnd, WCHAR* pch, ULONG cchReq, ULONG* pcchRet,
                         TS_RUNINFO* runs, ULONG cRunReq, ULONG* pcRunRet, LONG* pacpNext) override {
        LONG len = static_cast<LONG>(text.size());
        if (acpEnd < 0 || acpEnd > len) acpEnd = len;
        ULONG n = static_cast<ULONG>(acpEnd - acpStart);
        if (n > cchReq) n = cchReq;
        if (pch && n) wmemcpy(pch, text.data() + acpStart, n);
        *pcchRet = n;
        if (runs && cRunReq) {
            runs[0].uCount = n;
            runs[0].type = TS_RT_PLAIN;
            *pcRunRet = 1;
        } else {
            *pcRunRet = 0;
        }
        *pacpNext = acpStart + static_cast<LONG>(n);
        return S_OK;
    }
    STDMETHODIMP SetText(DWORD, LONG s, LONG e, const WCHAR* pch, ULONG cch, TS_TEXTCHANGE* ch) override {
        text.replace(static_cast<size_t>(s), static_cast<size_t>(e - s), pch ? pch : L"", cch);
        ch->acpStart = s;
        ch->acpOldEnd = e;
        ch->acpNewEnd = s + static_cast<LONG>(cch);
        selStart = selEnd = ch->acpNewEnd;
        return S_OK;
    }
    STDMETHODIMP GetFormattedText(LONG, LONG, IDataObject**) override { return E_NOTIMPL; }
    STDMETHODIMP GetEmbedded(LONG, REFGUID, REFIID, IUnknown**) override { return E_NOTIMPL; }
    STDMETHODIMP QueryInsertEmbedded(const GUID*, const FORMATETC*, BOOL* ok) override {
        *ok = FALSE;
        return S_OK;
    }
    STDMETHODIMP InsertEmbedded(DWORD, LONG, LONG, IDataObject*, TS_TEXTCHANGE*) override {
        return E_NOTIMPL;
    }
    STDMETHODIMP InsertTextAtSelection(DWORD flags, const WCHAR* pch, ULONG cch, LONG* ps, LONG* pe,
                                       TS_TEXTCHANGE* ch) override {
        if (flags & TS_IAS_QUERYONLY) {
            *ps = selStart;
            *pe = selEnd;
            return S_OK;
        }
        TS_TEXTCHANGE local{};
        SetText(0, selStart, selEnd, pch, cch, ch ? ch : &local);
        if (ps) *ps = (ch ? ch : &local)->acpStart;
        if (pe) *pe = (ch ? ch : &local)->acpNewEnd;
        return S_OK;
    }
    STDMETHODIMP InsertEmbeddedAtSelection(DWORD, IDataObject*, LONG*, LONG*, TS_TEXTCHANGE*) override {
        return E_NOTIMPL;
    }
    STDMETHODIMP RequestSupportedAttrs(DWORD, ULONG, const TS_ATTRID*) override { return S_OK; }
    STDMETHODIMP RequestAttrsAtPosition(LONG, ULONG, const TS_ATTRID*, DWORD) override { return S_OK; }
    STDMETHODIMP RequestAttrsTransitioningAtPosition(LONG, ULONG, const TS_ATTRID*, DWORD) override {
        return S_OK;
    }
    STDMETHODIMP FindNextAttrTransition(LONG, LONG halt, ULONG, const TS_ATTRID*, DWORD, LONG* next,
                                        BOOL* found, LONG* offset) override {
        *next = halt;
        *found = FALSE;
        *offset = 0;
        return S_OK;
    }
    STDMETHODIMP RetrieveRequestedAttrs(ULONG, TS_ATTRVAL*, ULONG* fetched) override {
        *fetched = 0;
        return S_OK;
    }
    STDMETHODIMP GetEndACP(LONG* acp) override {
        *acp = static_cast<LONG>(text.size());
        return S_OK;
    }
    STDMETHODIMP GetActiveView(TsViewCookie* vc) override {
        *vc = 1;
        return S_OK;
    }
    STDMETHODIMP GetACPFromPoint(TsViewCookie, const POINT*, DWORD, LONG*) override { return E_NOTIMPL; }
    STDMETHODIMP GetTextExt(TsViewCookie, LONG, LONG, RECT* rc, BOOL* clipped) override {
        *rc = RECT{0, 0, 10, 20};
        *clipped = FALSE;
        return S_OK;
    }
    STDMETHODIMP GetScreenExt(TsViewCookie, RECT* rc) override {
        *rc = RECT{0, 0, 400, 200};
        return S_OK;
    }
    STDMETHODIMP GetWnd(TsViewCookie, HWND* hwnd) override {
        *hwnd = nullptr;
        return S_OK;
    }

private:
    ULONG ref_ = 1;
    DWORD lock_ = 0;
    DWORD pending_ = 0;
    ComPtr<ITextStoreACPSink> sink_;
};

using DllGetClassObjectFn = HRESULT(STDAPICALLTYPE*)(REFCLSID, REFIID, void**);
using DllCanUnloadNowFn = HRESULT(STDAPICALLTYPE*)();

void TestComObject(DllGetClassObjectFn getClassObject, DllCanUnloadNowFn canUnload) {
    ComPtr<IClassFactory> factory;
    Check(SUCCEEDED(getClassObject(CLSID_FangCang, IID_PPV_ARGS(&factory))), "取得類別工廠");
    if (!factory) return;

    GUID other = CLSID_FangCang;
    other.Data1 ^= 1;
    ComPtr<IClassFactory> none;
    Check(getClassObject(other, IID_PPV_ARGS(&none)) == CLASS_E_CLASSNOTAVAILABLE,
          "未知 CLSID 回傳 CLASS_E_CLASSNOTAVAILABLE");

    ComPtr<ITfTextInputProcessorEx> tip;
    Check(SUCCEEDED(factory->CreateInstance(nullptr, IID_PPV_ARGS(&tip))), "建立文字服務");
    if (!tip) return;
    ComPtr<ITfKeyEventSink> keySink;
    ComPtr<ITfThreadMgrEventSink> tmSink;
    ComPtr<ITfCompositionSink> compSink;
    ComPtr<ITfDisplayAttributeProvider> attrProvider;
    Check(SUCCEEDED(tip.As(&keySink)), "QI ITfKeyEventSink");
    Check(SUCCEEDED(tip.As(&tmSink)), "QI ITfThreadMgrEventSink");
    Check(SUCCEEDED(tip.As(&compSink)), "QI ITfCompositionSink");
    Check(SUCCEEDED(tip.As(&attrProvider)), "QI ITfDisplayAttributeProvider");

    if (attrProvider) {
        ComPtr<IEnumTfDisplayAttributeInfo> e;
        attrProvider->EnumDisplayAttributeInfo(&e);
        ITfDisplayAttributeInfo* infos[2] = {};
        ULONG fetched = 0;
        if (e) e->Next(2, infos, &fetched);
        GUID g{};
        TF_DISPLAYATTRIBUTE da{};
        if (fetched >= 1) {
            infos[0]->GetGUID(&g);
            infos[0]->GetAttributeInfo(&da);
        }
        Check(fetched == 1 && g == GUID_AttrInput && da.bAttr == TF_ATTR_INPUT &&
                  da.lsStyle == TF_LS_SOLID,
              "顯示屬性：一項、輸入中、實線底線");
        for (ULONG i = 0; i < fetched; ++i) infos[i]->Release();
    }

    // 未啟用時不攔任何鍵。
    BOOL eaten = TRUE;
    if (keySink) keySink->OnTestKeyDown(nullptr, 'A', 0, &eaten);
    Check(eaten == FALSE, "未啟用時不攔鍵");

    Check(canUnload() == S_FALSE, "仍有物件時 DllCanUnloadNow 回傳 S_FALSE");
    keySink.Reset();
    tmSink.Reset();
    compSink.Reset();
    attrProvider.Reset();
    tip.Reset();
    factory.Reset();
    Check(canUnload() == S_OK, "全部釋放後 DllCanUnloadNow 回傳 S_OK");
}

void TestTyping(DllGetClassObjectFn getClassObject) {
    ComPtr<ITfThreadMgr> threadMgr;
    if (FAILED(CoCreateInstance(CLSID_TF_ThreadMgr, nullptr, CLSCTX_INPROC_SERVER,
                                IID_PPV_ARGS(&threadMgr)))) {
        Check(false, "建立 TSF thread manager");
        return;
    }
    TfClientId appClientId = TF_CLIENTID_NULL;
    Check(SUCCEEDED(threadMgr->Activate(&appClientId)), "啟用 TSF");

    // 建立文件。
    TextStore* store = new TextStore();
    ComPtr<ITfDocumentMgr> docMgr;
    ComPtr<ITfContext> context;
    TfEditCookie ecTextStore = 0;
    HRESULT hr = threadMgr->CreateDocumentMgr(&docMgr);
    if (SUCCEEDED(hr))
        hr = docMgr->CreateContext(appClientId, 0, static_cast<ITextStoreACP*>(store), &context,
                                   &ecTextStore);
    if (SUCCEEDED(hr)) hr = docMgr->Push(context.Get());
    if (SUCCEEDED(hr)) hr = threadMgr->SetFocus(docMgr.Get());
    Check(SUCCEEDED(hr), "建立 TSF 文件並設為焦點");
    if (FAILED(hr)) {
        store->Release();
        threadMgr->Deactivate();
        return;
    }

    // 建立並啟用文字服務。
    ComPtr<IClassFactory> factory;
    getClassObject(CLSID_FangCang, IID_PPV_ARGS(&factory));
    ComPtr<ITfTextInputProcessorEx> tip;
    if (factory) factory->CreateInstance(nullptr, IID_PPV_ARGS(&tip));
    ComPtr<ITfClientId> clientIdMgr;
    TfClientId tid = TF_CLIENTID_NULL;
    if (SUCCEEDED(threadMgr.As(&clientIdMgr))) clientIdMgr->GetClientId(CLSID_FangCang, &tid);
    Check(tip && tid != TF_CLIENTID_NULL, "取得文字服務的 client id");
    if (!tip) return;
    Check(SUCCEEDED(tip->ActivateEx(threadMgr.Get(), tid, 0)), "ActivateEx");

    ComPtr<ITfKeyEventSink> keys;
    tip.As(&keys);
    // 回傳 TRUE／FALSE；OnTestKeyDown 與 OnKeyDown 結果不一致時回傳 -1。
    auto press = [&](WPARAM vk) {
        BOOL testEaten = FALSE, eaten = FALSE;
        keys->OnTestKeyDown(context.Get(), vk, 0, &testEaten);
        keys->OnKeyDown(context.Get(), vk, 0, &eaten);
        return testEaten == eaten ? eaten : -1;
    };
    auto composing = [&]() {
        ComPtr<ITfContextComposition> cc;
        ComPtr<IEnumITfCompositionView> e;
        ComPtr<ITfCompositionView> v;
        ULONG f = 0;
        return SUCCEEDED(context.As(&cc)) && SUCCEEDED(cc->EnumCompositions(&e)) &&
               e->Next(1, &v, &f) == S_OK && f == 1;
    };

    // 「我」= hqi（竹手戈）。
    Check(press('H') == TRUE && press('Q') == TRUE && press('I') == TRUE, "字母鍵被吃掉");
    std::printf("       組字區：%s\n", Utf8(store->text).c_str());
    Check(store->text == L"竹手戈" && composing(), "組字區顯示字根「竹手戈」");
    Check(store->selStart == 3 && store->selEnd == 3, "游標在組字區尾端");
    Check(press(VK_SPACE) == TRUE, "空白鍵被吃掉");
    Check(store->text == L"我" && !composing(), "空白鍵送出「我」並結束組字");

    // 重碼取首選：su → 已；oj → 什。
    press('S'); press('U'); press(VK_SPACE);
    press('O'); press('J'); press(VK_SPACE);
    Check(store->text == L"我已什", "重碼送出首選字（已、什）");

    // Backspace 與 Esc。
    press('A'); press('M'); press(VK_BACK);
    Check(store->text == L"我已什日", "Backspace 刪一碼");
    Check(press(VK_ESCAPE) == TRUE && store->text == L"我已什" && !composing(), "Esc 清空組字");

    // 沒在組字時，空白、Enter、Backspace 放行。
    Check(press(VK_SPACE) == FALSE && press(VK_BACK) == FALSE && press(VK_RETURN) == FALSE,
          "沒在組字時放行空白、退格、Enter");
    Check(press(VK_OEM_COMMA) == FALSE && press(VK_LEFT) == FALSE, "沒在組字時放行標點與方向鍵");

    // 組字中其他鍵被吃掉但不改變組字。
    press('A');
    Check(press(VK_OEM_COMMA) == TRUE && press(VK_LEFT) == TRUE && store->text == L"我已什日",
          "組字中吃掉標點與方向鍵");
    press(VK_ESCAPE);

    // Enter 把打到一半的碼當英文送出。
    press('X'); press('Y'); press(VK_RETURN);
    Check(store->text == L"我已什xy", "Enter 送出英文字母");

    // 查無此碼：空白不送出，組字保留。
    press('Z'); press('Z'); press('Z'); press('Z'); press(VK_SPACE);
    Check(store->text == L"我已什xy重重重重" && composing(), "查無此碼時保留組字");
    press(VK_ESCAPE);

    // 最多五碼。
    for (WPARAM vk : {'A', 'B', 'C', 'D', 'E', 'F'}) press(vk);
    Check(store->text == L"我已什xy日月金木水", "組字最多五碼");
    press(VK_ESCAPE);

    // 焦點切換時取消組字。
    press('A');
    ComPtr<ITfThreadMgrEventSink> tmSink;
    tip.As(&tmSink);
    tmSink->OnSetFocus(nullptr, docMgr.Get());
    Check(store->text == L"我已什xy" && !composing(), "焦點切換時清掉組字區");
    Check(press(VK_SPACE) == FALSE, "焦點切換後引擎已重設");

    // 組字中停用輸入法。
    press('A');
    Check(SUCCEEDED(tip->Deactivate()), "Deactivate");
    Check(store->text == L"我已什xy" && !composing(), "停用時清掉組字區");

    keys.Reset();
    tmSink.Reset();
    tip.Reset();
    factory.Reset();
    docMgr->Pop(TF_POPF_ALL);
    context.Reset();
    docMgr.Reset();
    threadMgr->Deactivate();
    store->Release();
}

}  // namespace

int wmain() {
    SetConsoleOutputCP(CP_UTF8);
    AddVectoredExceptionHandler(1, ShowDebugStrings);
    if (FAILED(CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED))) return 2;

    wchar_t path[MAX_PATH];
    GetModuleFileNameW(nullptr, path, MAX_PATH);
    std::wstring dll(path);
    dll = dll.substr(0, dll.find_last_of(L'\\') + 1) + L"FangCang.dll";
    HMODULE mod = LoadLibraryW(dll.c_str());
    Check(mod != nullptr, "載入 FangCang.dll");
    if (!mod) return 1;
    auto getClassObject =
        reinterpret_cast<DllGetClassObjectFn>(GetProcAddress(mod, "DllGetClassObject"));
    auto canUnload = reinterpret_cast<DllCanUnloadNowFn>(GetProcAddress(mod, "DllCanUnloadNow"));
    Check(getClassObject && canUnload && GetProcAddress(mod, "DllRegisterServer") &&
              GetProcAddress(mod, "DllUnregisterServer"),
          "匯出四個 COM 函式");
    if (!getClassObject || !canUnload) return 1;

    TestComObject(getClassObject, canUnload);
    TestTyping(getClassObject);

    CoUninitialize();
    std::printf("\n%s（%d 項失敗）\n", g_failures ? "測試失敗" : "全部通過", g_failures);
    return g_failures ? 1 : 0;
}
