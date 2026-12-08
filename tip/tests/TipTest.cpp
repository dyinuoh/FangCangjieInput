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
#include <UIAutomation.h>
#include <wrl/client.h>

#include <algorithm>
#include <functional>
#include <cstdio>
#include <string>
#include <vector>

using Microsoft::WRL::ComPtr;

namespace {

// 與 tip/src/Globals.h 相同。
constexpr CLSID CLSID_FangCang = {
    0x12eaa442, 0xce24, 0x4757, {0x8e, 0x2a, 0x37, 0xf5, 0xaa, 0xad, 0x94, 0x81}};
constexpr GUID GUID_AttrInput = {
    0xea18fc01, 0x082c, 0x4253, {0x92, 0x99, 0x86, 0x7f, 0xbd, 0xd1, 0x2e, 0x75}};
constexpr GUID GUID_AttrConverted = {
    0x90db7018, 0xfa73, 0x4266, {0x8d, 0x85, 0x6c, 0x69, 0xb6, 0x1a, 0xab, 0xe3}};
constexpr GUID GUID_AttrTarget = {
    0xb255fb9d, 0x3d83, 0x4f97, {0x82, 0xcd, 0x6c, 0xd6, 0xfa, 0x04, 0x53, 0x5f}};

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

// ---- 測試用的使用者資料與選項：不碰使用者自己的設定與學習資料 ----

std::wstring g_userDir;     // FANGCANG_USER_DIR
std::wstring g_optionsKey;  // FANGCANG_OPTIONS_KEY（HKCU 之下）
std::wstring g_exeDir;

void SetTestOption(const wchar_t* name, DWORD value) {
    RegSetKeyValueW(HKEY_CURRENT_USER, g_optionsKey.c_str(), name, REG_DWORD, &value, sizeof(value));
}

void SetupTestEnvironment() {
    wchar_t buf[MAX_PATH];
    GetModuleFileNameW(nullptr, buf, MAX_PATH);
    g_exeDir = buf;
    g_exeDir = g_exeDir.substr(0, g_exeDir.find_last_of(L'\\') + 1);

    DWORD n = GetEnvironmentVariableW(L"FANGCANG_USER_DIR", buf, MAX_PATH);
    if (n > 0 && n < MAX_PATH) {
        g_userDir = buf;
    } else {
        GetTempPathW(MAX_PATH, buf);
        g_userDir = std::wstring(buf) + L"FangCangTipTest-" + std::to_wstring(GetCurrentProcessId());
        SetEnvironmentVariableW(L"FANGCANG_USER_DIR", g_userDir.c_str());
    }
    g_optionsKey = L"Software\\FangCang\\TipTest-" + std::to_wstring(GetCurrentProcessId());
    SetEnvironmentVariableW(L"FANGCANG_OPTIONS_KEY", g_optionsKey.c_str());
    // 預設值，但先不學習：前面的測試要的是固定的排序。
    SetTestOption(L"Learning", 0);
}

void CleanupTestEnvironment() { RegDeleteTreeW(HKEY_CURRENT_USER, g_optionsKey.c_str()); }

// 讀出所有學習記錄檔（journal\*.log）。
std::string ReadJournal() {
    std::string out;
    std::wstring dir = g_userDir + L"\\journal\\";
    WIN32_FIND_DATAW fd;
    HANDLE find = FindFirstFileW((dir + L"*.log").c_str(), &fd);
    if (find == INVALID_HANDLE_VALUE) return out;
    do {
        HANDLE h = CreateFileW((dir + fd.cFileName).c_str(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE,
                               nullptr, OPEN_EXISTING, 0, nullptr);
        if (h == INVALID_HANDLE_VALUE) continue;
        char chunk[4096];
        DWORD got = 0;
        while (ReadFile(h, chunk, sizeof(chunk), &got, nullptr) && got > 0) out.append(chunk, got);
        CloseHandle(h);
    } while (FindNextFileW(find, &fd));
    FindClose(find);
    return out;
}

// 以方倉助手（環境變數 FANGCANG_HELPER）合併學習記錄；沒有設定時略過。
bool RunHelperMerge() {
    wchar_t helper[MAX_PATH];
    DWORD n = GetEnvironmentVariableW(L"FANGCANG_HELPER", helper, MAX_PATH);
    if (n == 0 || n >= MAX_PATH) {
        std::printf("       （沒有設定 FANGCANG_HELPER，略過方倉助手合併的測試）\n");
        return false;
    }
    std::wstring cmd = L"\"" + std::wstring(helper) + L"\" --merge --user-dir \"" + g_userDir +
                       L"\" --system \"" + g_exeDir + L"data\\system.fcd\"";
    STARTUPINFOW si = {sizeof(si)};
    PROCESS_INFORMATION pi = {};
    bool ok = CreateProcessW(nullptr, cmd.data(), nullptr, nullptr, FALSE, CREATE_NO_WINDOW, nullptr, nullptr,
                             &si, &pi) != FALSE;
    DWORD code = 1;
    if (ok) {
        WaitForSingleObject(pi.hProcess, 30000);
        GetExitCodeProcess(pi.hProcess, &code);
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
    }
    Check(ok && code == 0, "方倉助手合併學習記錄");
    DWORD attrs = GetFileAttributesW((g_userDir + L"\\user.snap").c_str());
    Check(attrs != INVALID_FILE_ATTRIBUTES, "產生 user.snap");
    return ok && code == 0 && attrs != INVALID_FILE_ATTRIBUTES;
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
        ITfDisplayAttributeInfo* infos[4] = {};
        ULONG fetched = 0;
        if (e) e->Next(4, infos, &fetched);
        GUID g[3]{};
        TF_DISPLAYATTRIBUTE da[3]{};
        for (ULONG i = 0; i < fetched && i < 3; ++i) {
            infos[i]->GetGUID(&g[i]);
            infos[i]->GetAttributeInfo(&da[i]);
        }
        Check(fetched == 3, "顯示屬性：三項");
        Check(g[0] == GUID_AttrInput && da[0].bAttr == TF_ATTR_INPUT && da[0].lsStyle == TF_LS_DOT,
              "顯示屬性：輸入中為虛線");
        Check(g[1] == GUID_AttrConverted && da[1].bAttr == TF_ATTR_CONVERTED && da[1].lsStyle == TF_LS_SOLID,
              "顯示屬性：已選的字為實線");
        Check(g[2] == GUID_AttrTarget && da[2].bAttr == TF_ATTR_TARGET_CONVERTED && da[2].fBoldLine,
              "顯示屬性：正在改的字為粗線");
        ComPtr<ITfDisplayAttributeInfo> one;
        Check(SUCCEEDED(attrProvider->GetDisplayAttributeInfo(GUID_AttrTarget, &one)) && one,
              "以 GUID 取得顯示屬性");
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

// 收 UI element 事件；showUi 決定是否讓輸入法自己畫候選視窗（FALSE 即 UILess）。
class UIElementSink final : public ITfUIElementSink {
public:
    BOOL showUi = TRUE;
    DWORD lastId = TF_INVALID_UIELEMENTID;
    int begins = 0, updates = 0, ends = 0;

    STDMETHODIMP QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_INVALIDARG;
        *ppv = nullptr;
        if (riid == IID_IUnknown || riid == IID_ITfUIElementSink) {
            *ppv = static_cast<ITfUIElementSink*>(this);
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
    STDMETHODIMP BeginUIElement(DWORD id, BOOL* pbShow) override {
        lastId = id;
        ++begins;
        if (pbShow) *pbShow = showUi;
        return S_OK;
    }
    STDMETHODIMP UpdateUIElement(DWORD) override {
        ++updates;
        return S_OK;
    }
    STDMETHODIMP EndUIElement(DWORD) override {
        ++ends;
        return S_OK;
    }

private:
    ULONG ref_ = 1;
};

// 設定本執行緒的鍵盤狀態（GetKeyState 讀的就是它），模擬按住 Shift、關掉 CapsLock。
void SetShift(bool down) {
    BYTE ks[256];
    GetKeyboardState(ks);
    ks[VK_SHIFT] = ks[VK_LSHIFT] = down ? 0x80 : 0;
    ks[VK_RSHIFT] = 0;
    ks[VK_CAPITAL] = 0;
    ks[VK_CONTROL] = ks[VK_LCONTROL] = ks[VK_RCONTROL] = 0;
    ks[VK_MENU] = ks[VK_LMENU] = ks[VK_RMENU] = 0;
    SetKeyboardState(ks);
}

void SetCtrlAlt(bool down) {
    BYTE ks[256];
    GetKeyboardState(ks);
    ks[VK_CONTROL] = ks[VK_LCONTROL] = down ? 0x80 : 0;
    ks[VK_MENU] = ks[VK_LMENU] = down ? 0x80 : 0;
    ks[VK_RCONTROL] = ks[VK_RMENU] = 0;
    SetKeyboardState(ks);
}

HWND FindCandidateWindow() {
    HWND h = nullptr;
    while ((h = FindWindowExW(nullptr, h, L"FangCangCandidateWindow", nullptr)) != nullptr) {
        if (GetWindowThreadProcessId(h, nullptr) == GetCurrentThreadId()) return h;
    }
    return nullptr;
}

// 用 UI Automation 讀候選視窗的 AutomationId 與 Name。UIA 用戶端不能跑在視窗的執行緒上，
// 所以開一條執行緒去讀，本執行緒同時處理訊息（WM_GETOBJECT）。
bool ReadUia(HWND hwnd, std::wstring* automationId, std::wstring* name) {
    struct Ctx {
        HWND hwnd;
        std::wstring id, name;
        bool ok = false;
    } ctx{hwnd};
    HANDLE th = CreateThread(
        nullptr, 0,
        [](void* p) -> DWORD {
            auto* c = static_cast<Ctx*>(p);
            if (FAILED(CoInitializeEx(nullptr, COINIT_MULTITHREADED))) return 1;
            {
                ComPtr<IUIAutomation> uia;
                ComPtr<IUIAutomationElement> el;
                if (SUCCEEDED(CoCreateInstance(__uuidof(CUIAutomation), nullptr, CLSCTX_INPROC_SERVER,
                                               IID_PPV_ARGS(&uia))) &&
                    SUCCEEDED(uia->ElementFromHandle(c->hwnd, &el)) && el) {
                    BSTR b = nullptr;
                    if (SUCCEEDED(el->get_CurrentAutomationId(&b)) && b) {
                        c->id = b;
                        SysFreeString(b);
                    }
                    b = nullptr;
                    if (SUCCEEDED(el->get_CurrentName(&b)) && b) {
                        c->name = b;
                        SysFreeString(b);
                    }
                    c->ok = true;
                }
            }
            CoUninitialize();
            return 0;
        },
        &ctx, 0, nullptr);
    if (!th) return false;
    const ULONGLONG deadline = GetTickCount64() + 10000;
    while (GetTickCount64() < deadline) {
        DWORD r = MsgWaitForMultipleObjects(1, &th, FALSE, 100, QS_ALLINPUT);
        if (r == WAIT_OBJECT_0) break;
        MSG msg;
        while (PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    const bool done = WaitForSingleObject(th, 0) == WAIT_OBJECT_0;
    CloseHandle(th);
    if (!done) return false;
    *automationId = ctx.id;
    *name = ctx.name;
    return ctx.ok;
}

// 應用程式端的唯讀 edit session，用來讀組字區的顯示屬性。
class ReadSession final : public ITfEditSession {
public:
    explicit ReadSession(std::function<void(TfEditCookie)> fn) : fn_(std::move(fn)) {}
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
    STDMETHODIMP_(ULONG) AddRef() override { return ++ref_; }
    STDMETHODIMP_(ULONG) Release() override {
        ULONG r = --ref_;
        if (r == 0) delete this;
        return r;
    }
    STDMETHODIMP DoEditSession(TfEditCookie ec) override {
        fn_(ec);
        return S_OK;
    }

private:
    ULONG ref_ = 1;
    std::function<void(TfEditCookie)> fn_;
};

void TestTyping(DllGetClassObjectFn getClassObject) {
    SetShift(false);
    ComPtr<ITfThreadMgr> threadMgr;
    if (FAILED(CoCreateInstance(CLSID_TF_ThreadMgr, nullptr, CLSCTX_INPROC_SERVER,
                                IID_PPV_ARGS(&threadMgr)))) {
        Check(false, "建立 TSF thread manager");
        return;
    }
    TfClientId appClientId = TF_CLIENTID_NULL;
    Check(SUCCEEDED(threadMgr->Activate(&appClientId)), "啟用 TSF");

    // 應用程式端的 UI element sink（模擬支援 UILess 的應用程式，例如全螢幕遊戲）。
    UIElementSink* uiSink = new UIElementSink();
    DWORD uiSinkCookie = TF_INVALID_COOKIE;
    {
        ComPtr<ITfSource> src;
        if (SUCCEEDED(threadMgr.As(&src)))
            src->AdviseSink(IID_ITfUIElementSink, static_cast<ITfUIElementSink*>(uiSink), &uiSinkCookie);
    }
    Check(uiSinkCookie != TF_INVALID_COOKIE, "註冊 ITfUIElementSink");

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

    ComPtr<ITfCompartmentMgr> compMgr;
    threadMgr.As(&compMgr);
    auto compartment = [&](REFGUID g) {
        ComPtr<ITfCompartment> c;
        if (compMgr) compMgr->GetCompartment(g, &c);
        return c;
    };
    auto readCompartment = [&](REFGUID g) -> LONG {
        VARIANT v;
        VariantInit(&v);
        ComPtr<ITfCompartment> c = compartment(g);
        if (!c || c->GetValue(&v) != S_OK || v.vt != VT_I4) return -1;
        return v.lVal;
    };
    // 應用程式（不是輸入法）改 compartment。
    auto writeCompartment = [&](REFGUID g, LONG value) {
        VARIANT v;
        VariantInit(&v);
        v.vt = VT_I4;
        v.lVal = value;
        ComPtr<ITfCompartment> c = compartment(g);
        return c && SUCCEEDED(c->SetValue(appClientId, &v));
    };
    const LONG kNative = TF_CONVERSIONMODE_NATIVE, kFull = TF_CONVERSIONMODE_FULLSHAPE;
    Check(readCompartment(GUID_COMPARTMENT_KEYBOARD_OPENCLOSE) == 1, "啟用後 OPENCLOSE = 1");
    Check(readCompartment(GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION) == kNative,
          "啟用後 conversion compartment = 中文、半形");

    ComPtr<ITfKeyEventSink> keys;
    tip.As(&keys);
    // 回傳 TRUE／FALSE；OnTestKeyDown 與 OnKeyDown 結果不一致時回傳 -1。
    auto press = [&](WPARAM vk) {
        BOOL testEaten = FALSE, eaten = FALSE;
        keys->OnTestKeyDown(context.Get(), vk, 0, &testEaten);
        keys->OnKeyDown(context.Get(), vk, 0, &eaten);
        return testEaten == eaten ? eaten : -1;
    };
    auto shifted = [&](WPARAM vk) {
        SetShift(true);
        int r = press(vk);
        SetShift(false);
        return r;
    };
    // 單按 Shift：按下、放開，中間沒有別的鍵。回傳 key up 是否被吃掉。
    auto tapShift = [&]() {
        SetShift(true);
        BOOL a = FALSE, b = FALSE;
        keys->OnTestKeyDown(context.Get(), VK_SHIFT, 0, &a);
        keys->OnKeyDown(context.Get(), VK_SHIFT, 0, &b);
        SetShift(false);
        BOOL testUp = FALSE, up = FALSE;
        keys->OnTestKeyUp(context.Get(), VK_SHIFT, 0, &testUp);
        if (testUp) keys->OnKeyUp(context.Get(), VK_SHIFT, 0, &up);
        return a == FALSE && b == FALSE && testUp && up;
    };
    auto composing = [&]() {
        ComPtr<ITfContextComposition> cc;
        ComPtr<IEnumITfCompositionView> e;
        ComPtr<ITfCompositionView> v;
        ULONG f = 0;
        return SUCCEEDED(context.As(&cc)) && SUCCEEDED(cc->EnumCompositions(&e)) &&
               e->Next(1, &v, &f) == S_OK && f == 1;
    };
    ComPtr<ITfUIElementMgr> uiMgr;
    threadMgr.As(&uiMgr);
    // 目前的候選清單（經 TSF 的 UI element 取得，與應用程式在 UILess 模式看到的一樣）。
    auto candidateList = [&]() {
        ComPtr<ITfUIElement> el;
        ComPtr<ITfCandidateListUIElementBehavior> list;
        if (uiMgr && uiSink->lastId != TF_INVALID_UIELEMENTID &&
            SUCCEEDED(uiMgr->GetUIElement(uiSink->lastId, &el)) && el)
            el.As(&list);
        return list;
    };
    auto candidates = [&]() {
        std::vector<std::wstring> out;
        ComPtr<ITfCandidateListUIElementBehavior> list = candidateList();
        UINT n = 0;
        if (list && SUCCEEDED(list->GetCount(&n))) {
            for (UINT i = 0; i < n; ++i) {
                BSTR b = nullptr;
                list->GetString(i, &b);
                out.emplace_back(b ? b : L"");
                SysFreeString(b);
            }
        }
        return out;
    };
    auto windowVisible = [&]() {
        HWND h = FindCandidateWindow();
        return h && IsWindowVisible(h);
    };
    // Enter 送出組字區，再以 Esc 關掉送出後的聯想詞（沒有聯想時 Esc 放行，不影響）。
    auto commit = [&]() {
        press(VK_RETURN);
        press(VK_ESCAPE);
    };
    // 文件 [start, start+len) 每個字的顯示屬性：0 輸入中、1 已選、2 改字中、- 沒有、? 其他。
    ComPtr<ITfCategoryMgr> catMgr;
    CoCreateInstance(CLSID_TF_CategoryMgr, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&catMgr));
    auto attrsAt = [&](LONG start, LONG len) {
        std::wstring out;
        auto* session = new ReadSession([&](TfEditCookie ec) {
            ComPtr<ITfProperty> prop;
            if (FAILED(context->GetProperty(GUID_PROP_ATTRIBUTE, &prop)) || !prop) return;
            for (LONG i = start; i < start + len; ++i) {
                ComPtr<ITfRange> r;
                LONG moved = 0;
                if (FAILED(context->GetStart(ec, &r)) || !r) return;
                r->ShiftEnd(ec, i + 1, &moved, nullptr);
                r->ShiftStart(ec, i, &moved, nullptr);
                VARIANT v;
                VariantInit(&v);
                wchar_t ch = L'-';
                GUID g{};
                if (prop->GetValue(ec, r.Get(), &v) == S_OK && v.vt == VT_I4 && catMgr &&
                    SUCCEEDED(catMgr->GetGUID(static_cast<TfGuidAtom>(v.lVal), &g))) {
                    ch = g == GUID_AttrInput ? L'0'
                         : g == GUID_AttrConverted ? L'1'
                         : g == GUID_AttrTarget ? L'2'
                                                : L'?';
                }
                VariantClear(&v);
                out.push_back(ch);
            }
        });
        HRESULT hrSession = E_FAIL;
        context->RequestEditSession(appClientId, session, TF_ES_SYNC | TF_ES_READ, &hrSession);
        session->Release();
        return out;
    };
    std::wstring expect;

    // ---- 組字與候選視窗 ----
    // 「我」= hqi（竹手戈）。
    Check(press('H') == TRUE && press('Q') == TRUE && press('I') == TRUE, "字母鍵被吃掉");
    std::printf("       組字區：%s\n", Utf8(store->text).c_str());
    Check(store->text == L"竹手戈" && composing(), "組字區顯示字根「竹手戈」");
    Check(store->selStart == 3 && store->selEnd == 3, "游標在組字區尾端");
    Check(attrsAt(0, 3) == L"000", "字根是「輸入中」底線");
    Check(uiSink->begins == 1, "有候選時 BeginUIElement");
    std::vector<std::wstring> c = candidates();
    Check(!c.empty() && c[0] == L"我", "候選清單首選為「我」");
    Check(windowVisible(), "應用程式不接手時，輸入法自己顯示候選視窗");
    if (HWND h = FindCandidateWindow()) {
        std::wstring id, name;
        bool ok = ReadUia(h, &id, &name);
        std::printf("       UIA：AutomationId=%s，Name=%s\n", Utf8(id).c_str(), Utf8(name).c_str());
        Check(ok && id == L"IME_Candidate_Window", "UIA AutomationId = IME_Candidate_Window");
        Check(ok && name.rfind(L"我", 0) == 0, "UIA Name 以反白的候選字開頭");
        LONG_PTR ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
        Check((ex & WS_EX_NOACTIVATE) && (ex & WS_EX_TOPMOST) && (ex & WS_EX_TOOLWINDOW),
              "候選視窗不搶焦點、置頂、不在工作列");
    }
    Check(press(VK_SPACE) == TRUE, "空白鍵被吃掉");
    Check(store->text == L"我" && composing(), "空白鍵把「我」放進組字區，還沒送出");
    Check(attrsAt(0, 1) == L"1", "組字區中已選的字是「已選」底線");
    c = candidates();
    Check(!c.empty() && c[0] == L"們" && windowVisible(), "選字後候選窗顯示聯想詞（們…）");
    Check(press(VK_RETURN) == TRUE, "Enter 被吃掉");
    expect += L"我";
    Check(store->text == expect && !composing(), "Enter 送出組字區");
    Check(press(VK_ESCAPE) == TRUE, "送出後的聯想詞以 Esc 關掉");
    Check(uiSink->ends == 1 && !windowVisible(), "關掉聯想後 EndUIElement、候選視窗隱藏");

    // 重碼：su → 已、己、㔾。空白放首選，數字鍵選字。
    press('S'); press('U');
    c = candidates();
    Check(c.size() == 3 && c[0] == L"已" && c[1] == L"己", "su 的候選為 已、己…");
    press(VK_SPACE);
    commit();
    press('S'); press('U');
    Check(press('2') == TRUE, "組字中數字鍵被吃掉");
    commit();
    expect += L"已己";
    Check(store->text == expect, "數字 2 選第二個候選「己」");

    // 方向鍵移動反白後空白；Home／End。
    press('S'); press('U');
    Check(press(VK_RIGHT) == TRUE && press(VK_SPACE) == TRUE, "方向鍵移動反白");
    commit();
    press('S'); press('U'); press(VK_END); press(VK_HOME); press(VK_DOWN); press(VK_DOWN);
    press(VK_UP); press(VK_SPACE);
    commit();
    expect += L"己己";
    Check(store->text == expect, "右／下移到下一個、Home／End 跳到頭尾");
    Check(press('9') == FALSE, "沒在組字時數字鍵放行");

    // ---- 重碼自動挑字、簡碼打詞 ----
    press('H'); press('B'); press('U'); press(VK_SPACE);  // 自
    press('S'); press('U');
    c = candidates();
    Check(!c.empty() && c[0] == L"已", "su 單獨的首選是「已」");
    press(VK_SPACE);
    Check(store->text == expect + L"自己", "「自」之後的 su 自動改成「己」");
    commit();
    expect += L"自己";
    for (WPARAM vk : {'L', 'L', 'Y', 'K'}) press(vk);  // 中文的詞碼
    c = candidates();
    Check(!c.empty() && c[0] == L"中文", "簡碼打詞：llyk 是「中文」");
    press(VK_SPACE);
    commit();
    expect += L"中文";
    Check(store->text == expect, "送出「中文」");

    // ---- 組字區游標、改字 ----
    press('H'); press('Q'); press('I'); press(VK_SPACE);  // 我
    press('S'); press('U'); press(VK_SPACE);             // 已
    press(VK_ESCAPE);                                    // 關聯想（組字區保留）
    Check(store->text == expect + L"我已" && composing(), "Esc 只關聯想，組字區保留");
    Check(press(VK_LEFT) == TRUE, "組字區中左鍵被吃掉");
    const LONG base = static_cast<LONG>(expect.size());
    Check(store->selStart == base + 1, "左鍵把游標移到「已」之前");
    Check(press(VK_DOWN) == TRUE, "下鍵開啟改字清單");
    c = candidates();
    Check(c.size() == 3 && c[0] == L"已", "改字清單是「已」那一碼的候選");
    Check(attrsAt(base, 2) == L"12", "正在改的字是「改字中」底線");
    press('2');
    Check(store->text == expect + L"我己" && composing(), "改成「己」");
    press(VK_HOME);
    press('L'); press(VK_SPACE);  // 在最前面插入「中」
    press(VK_ESCAPE);
    Check(store->text == expect + L"中我己" && store->selStart == base + 1, "在游標處插入");
    Check(press(VK_DELETE) == TRUE && store->text == expect + L"中己", "Delete 刪游標後的字");
    Check(press(VK_BACK) == TRUE && store->text == expect + L"己", "Backspace 刪游標前的字");
    commit();
    expect += L"己";

    // ---- 聯想詞 ----
    press('I'); press('R'); press(VK_SPACE);  // 台
    c = candidates();
    Check(c.size() >= 2 && c[0] == L"灣" && c[1] == L"北", "「台」的聯想：灣、北…");
    Check(shifted('2') == TRUE, "Shift+2 被吃掉");
    Check(store->text == expect + L"台北" && composing(), "Shift+2 選聯想詞「北」放進組字區");
    commit();
    expect += L"台北";
    Check(store->text == expect, "送出「台北」");
    press('I'); press('R'); press(VK_SPACE);
    press(VK_RETURN);
    expect += L"台";
    Check(windowVisible() && !candidates().empty(), "送出後顯示聯想詞");
    Check(press(VK_LEFT) == FALSE && !windowVisible(), "放行的鍵讓聯想詞消失");

    // 頂字：組字中打標點，反白的字與標點都進組字區。
    press('H'); press('Q'); press('I');
    Check(press(VK_OEM_COMMA) == TRUE, "組字中標點被吃掉");
    Check(store->text == expect + L"我，" && composing(), "標點頂字：「我」與「，」進組字區");
    commit();
    expect += L"我，";

    // 中文模式下單打標點輸出中文標點（組字區是空的：直接送出）。
    press(VK_OEM_PERIOD);
    shifted(VK_OEM_1);   // :
    shifted('1');        // !
    expect += L"。：！";
    Check(store->text == expect, "中文標點：。：！");
    shifted(VK_OEM_4);   // {
    press(VK_OEM_4);     // [
    expect += L"『「";
    Check(store->text == expect, "引號：『「");

    // 沒在組字時放行的鍵。
    Check(press(VK_SPACE) == FALSE && press(VK_BACK) == FALSE && press(VK_RETURN) == FALSE,
          "沒在組字時放行空白、退格、Enter");
    Check(press(VK_LEFT) == FALSE && press(VK_HOME) == FALSE && press(VK_DELETE) == FALSE,
          "沒在組字時放行方向鍵與 Delete");
    Check(shifted('A') == FALSE, "Shift+字母（大寫）放行");

    // Backspace 與 Esc。
    press('A'); press('M'); press(VK_BACK);
    Check(store->text == expect + L"日", "Backspace 刪一碼");
    Check(press(VK_ESCAPE) == TRUE && store->text == expect && !composing(), "Esc 清空組字");

    // Enter 把打到一半的碼當英文送出。
    press('X'); press('Y'); press(VK_RETURN);
    expect += L"xy";
    Check(store->text == expect, "Enter 送出英文字母");

    // 查無此碼：空白不送出，組字保留，也沒有候選視窗。
    press('Z'); press('Z'); press('Z'); press('Z');
    Check(press(VK_SPACE) == TRUE, "查無此碼時空白被吃掉");
    Check(store->text == expect + L"重重重重" && composing(), "查無此碼時保留組字");
    Check(candidates().empty() && !windowVisible(), "查無此碼時不顯示候選");
    press(VK_ESCAPE);

    // 最多五碼。
    for (WPARAM vk : {'A', 'B', 'C', 'D', 'E', 'F'}) press(vk);
    Check(store->text == expect + L"日月金木水", "組字最多五碼");
    press(VK_ESCAPE);

    // ---- 萬用字元 ----
    press('H');
    Check(shifted(VK_OEM_2) == TRUE, "組字中「?」被吃掉");  // ?
    press('I');
    c = candidates();
    std::printf("       h?i：%zu 個候選，首選 %s\n", c.size(), c.empty() ? "" : Utf8(c[0]).c_str());
    Check(std::find(c.begin(), c.end(), L"我") != c.end(), "h?i 找得到「我」");
    press(VK_ESCAPE);
    press('H'); press('Q');
    shifted('8');  // *
    c = candidates();
    Check(c.size() > 1 && std::find(c.begin(), c.end(), L"我") != c.end(), "hq* 找得到多個字（含「我」）");
    press(VK_ESCAPE);

    // ---- 符號表 ----
    Check(press(VK_OEM_3) == TRUE && composing(), "` 開啟符號表");
    Check(store->text == expect + L"符", "符號表的組字區顯示「符」");
    c = candidates();
    Check(c.size() >= 80 && c[0] == L"，", "符號表有八十個以上的符號");
    press(VK_NEXT);  // 下一頁
    press('1');
    expect += c.size() > 9 ? c[9] : L"?";
    Check(store->text == expect && !composing(), "符號表翻頁後以數字選字");

    // ---- 中英切換（單按 Shift）----
    press('H'); press('Q'); press('I'); press(VK_SPACE);
    press('A');
    Check(tapShift(), "單按 Shift 的放開被吃掉");
    expect += L"我a";
    Check(store->text == expect && !composing(), "切到英文時，組字區的字與打到一半的碼（當英文）送出");
    Check(readCompartment(GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION) == 0,
          "英文模式 conversion compartment = 0");
    Check(press('A') == FALSE && press(VK_OEM_COMMA) == FALSE, "英文模式放行字母與標點");
    Check(tapShift() && readCompartment(GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION) == kNative,
          "再按一次 Shift 回到中文");
    // Shift 與其他鍵一起按不算切換。
    SetShift(true);
    BOOL tmp = FALSE;
    keys->OnTestKeyDown(context.Get(), VK_SHIFT, 0, &tmp);
    keys->OnKeyDown(context.Get(), VK_SHIFT, 0, &tmp);
    press('A');
    SetShift(false);
    BOOL up = TRUE;
    keys->OnTestKeyUp(context.Get(), VK_SHIFT, 0, &up);
    Check(up == FALSE && readCompartment(GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION) == kNative,
          "Shift+A 之後放開 Shift 不切換");

    // ---- 全半形（Shift+空白）----
    Check(shifted(VK_SPACE) == TRUE, "Shift+空白被吃掉");
    Check(readCompartment(GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION) == (kNative | kFull),
          "全形時 conversion compartment 含 FULLSHAPE");
    press('1');
    press(VK_SPACE);
    expect += L"１　";
    Check(store->text == expect, "全形數字與全形空白");
    tapShift();  // 英文全形
    press('B');
    expect += L"ｂ";
    Check(store->text == expect, "英文全形輸出全形字母");
    tapShift();
    shifted(VK_SPACE);
    Check(readCompartment(GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION) == kNative, "切回半形");
    Check(press('1') == FALSE, "半形時數字放行");

    // ---- 應用程式改 compartment ----
    Check(writeCompartment(GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION, 0) && press('A') == FALSE,
          "應用程式把 conversion 設成英文後放行字母");
    writeCompartment(GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION, kNative);
    Check(press('A') == TRUE, "設回中文後攔字母");
    press(VK_ESCAPE);
    press('H'); press('Q'); press('I'); press(VK_SPACE); press('A');
    expect += L"我";
    Check(writeCompartment(GUID_COMPARTMENT_KEYBOARD_OPENCLOSE, 0) && !composing() &&
              store->text == expect,
          "關閉輸入法（OPENCLOSE = 0）時送出已選的字、丟掉打到一半的碼");
    Check(press('A') == FALSE, "輸入法關閉時放行所有鍵");
    writeCompartment(GUID_COMPARTMENT_KEYBOARD_OPENCLOSE, 1);

    // ---- UILess：應用程式自己畫候選，透過 behavior 介面選字 ----
    uiSink->showUi = FALSE;
    press('S'); press('U');
    Check(!windowVisible(), "UILess 時輸入法不畫候選視窗");
    ComPtr<ITfCandidateListUIElementBehavior> list = candidateList();
    UINT sel = 99, pages = 0;
    if (list) {
        DWORD flags = 0;
        list->GetUpdatedFlags(&flags);
        list->GetPageIndex(nullptr, 0, &pages);
        Check((flags & TF_CLUIE_COUNT) && (flags & TF_CLUIE_STRING), "UpdatedFlags 含 COUNT、STRING");
        list->SetSelection(1);
        list->GetSelection(&sel);
    }
    Check(list && pages == 1 && sel == 1, "UILess：SetSelection 移動反白");
    Check(list && SUCCEEDED(list->Finalize()), "UILess：Finalize");
    Check(store->text == expect + L"己" && composing(), "Finalize 把反白的「己」放進組字區");
    commit();
    expect += L"己";
    press('S'); press('U');
    list = candidateList();
    Check(list && SUCCEEDED(list->Abort()) && store->text == expect && !composing(),
          "UILess：Abort 放棄組字");
    list.Reset();
    uiSink->showUi = TRUE;

    // ---- 應用程式結束組字、焦點切換、停用：已選的字留下，字根去掉 ----
    press('H'); press('Q'); press('I'); press(VK_SPACE); press('A');
    ComPtr<ITfContextOwnerCompositionServices> owner;
    context.As(&owner);
    Check(owner && SUCCEEDED(owner->TerminateComposition(nullptr)), "應用程式結束組字");
    expect += L"我";
    Check(store->text == expect && !composing(), "應用程式結束組字時保留已選的字");
    Check(press(VK_SPACE) == FALSE, "結束組字後引擎已重設");

    press('H'); press('Q'); press('I'); press(VK_SPACE); press('A');
    ComPtr<ITfThreadMgrEventSink> tmSink;
    tip.As(&tmSink);
    tmSink->OnSetFocus(nullptr, docMgr.Get());
    expect += L"我";
    Check(store->text == expect && !composing() && !windowVisible(), "焦點切換時送出已選的字、清掉候選");
    Check(press(VK_SPACE) == FALSE, "焦點切換後引擎已重設");

    press('H'); press('Q'); press('I'); press(VK_SPACE); press('A');
    Check(SUCCEEDED(tip->Deactivate()), "Deactivate");
    expect += L"我";
    Check(store->text == expect && !composing(), "停用時送出已選的字");
    Check(uiSink->begins == uiSink->ends, "每個 BeginUIElement 都有 EndUIElement");

    // ---- 自動學習：手動選字寫入學習記錄 → 方倉助手合併成快照 → 新的引擎載入 ----
    SetTestOption(L"Learning", 1);
    Check(SUCCEEDED(tip->ActivateEx(threadMgr.Get(), tid, 0)), "開啟學習後重新啟用");
    press('S'); press('U');
    c = candidates();
    Check(!c.empty() && c[0] == L"已", "學習前 su 的首選是「已」");
    press('2');
    commit();
    expect += L"己";

    // 手動加詞：組字區裡選好的「中天」按 Ctrl+Alt+=。
    auto ctrlAltPlus = [&]() {
        SetCtrlAlt(true);
        int r = press(VK_OEM_PLUS);
        SetCtrlAlt(false);
        return r;
    };
    press('L'); press(VK_SPACE); press('M'); press('K'); press(VK_SPACE);
    press(VK_ESCAPE);  // 關聯想（組字區保留）
    Check(ctrlAltPlus() == TRUE && windowVisible(), "Ctrl+Alt+= 加詞並顯示提示");
    press(VK_ESCAPE);
    Check(store->text == expect && !composing() && !windowVisible(), "按鍵收掉提示，Esc 清空組字區");
    press('L'); press('L'); press('M'); press('K');
    c = candidates();
    Check(std::find(c.begin(), c.end(), L"中天") != c.end(), "加的詞立刻可以用詞碼 llmk 打出");
    press(VK_ESCAPE);
    // 沒有組字區時取選取的文字（文件開頭的兩個字）。
    const std::wstring selected = store->text.substr(0, 2);
    store->selStart = 0;
    store->selEnd = 2;
    Check(ctrlAltPlus() == TRUE && store->text == expect, "選取文字後 Ctrl+Alt+=");
    store->selStart = store->selEnd = static_cast<LONG>(store->text.size());
    press(VK_ESCAPE);
    Check(SUCCEEDED(tip->Deactivate()) && store->text == expect, "手動選「己」後停用");
    std::string journal = ReadJournal();
    Check(journal.find("\tp\t3\tsu\t" + Utf8(L"己") + "\n") != std::string::npos, "學習記錄有「su → 己」的選字");
    Check(journal.find("\tp\t3\thqi\t") == std::string::npos, "直接按空白取首選不記錄");
    Check(journal.find("\tw\t" + Utf8(L"中天") + "\n") != std::string::npos, "學習記錄有手動加的詞「中天」");
    Check(journal.find("\tw\t" + Utf8(selected) + "\n") != std::string::npos, "學習記錄有選取文字加的詞");

    if (RunHelperMerge()) {
        Check(SUCCEEDED(tip->ActivateEx(threadMgr.Get(), tid, 0)), "合併後重新啟用");
        press('S'); press('U');
        c = candidates();
        Check(!c.empty() && c[0] == L"己", "新的引擎從快照學到 su 首選「己」");
        press(VK_ESCAPE);
        press('L'); press('L'); press('M'); press('K');
        c = candidates();
        Check(std::find(c.begin(), c.end(), L"中天") != c.end(), "快照裡有手動加的詞「中天」");
        press(VK_ESCAPE);
        // 簡易模式（選項在取得焦點時重新讀取）。
        SetTestOption(L"Quick", 1);
        tmSink->OnSetFocus(docMgr.Get(), docMgr.Get());
        press('H'); press('I');
        c = candidates();
        Check(!c.empty() && c[0] == L"的", "簡易模式：hi 的首選是「的」");
        press(VK_ESCAPE);
        SetTestOption(L"Quick", 0);
        Check(SUCCEEDED(tip->Deactivate()) && store->text == expect, "再次停用");
    }
    std::printf("       最後文件：%s\n", Utf8(store->text).c_str());

    keys.Reset();
    tmSink.Reset();
    tip.Reset();
    factory.Reset();
    docMgr->Pop(TF_POPF_ALL);
    context.Reset();
    docMgr.Reset();
    {
        ComPtr<ITfSource> src;
        if (uiSinkCookie != TF_INVALID_COOKIE && SUCCEEDED(threadMgr.As(&src))) src->UnadviseSink(uiSinkCookie);
    }
    uiMgr.Reset();
    compMgr.Reset();
    threadMgr->Deactivate();
    uiSink->Release();
    store->Release();
}


}  // namespace

int wmain() {
    SetConsoleOutputCP(CP_UTF8);
    AddVectoredExceptionHandler(1, ShowDebugStrings);
    if (FAILED(CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED))) return 2;
    SetupTestEnvironment();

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

    CleanupTestEnvironment();
    CoUninitialize();
    std::printf("\n%s（%d 項失敗）\n", g_failures ? "測試失敗" : "全部通過", g_failures);
    return g_failures ? 1 : 0;
}
