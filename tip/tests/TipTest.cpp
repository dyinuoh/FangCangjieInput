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
#include <ctffunc.h>
#include <textstor.h>
#include <UIAutomation.h>
#include <userenv.h>
#include <wrl/client.h>

#include <algorithm>
#include <atomic>
#include <chrono>
#include <functional>
#include <cstdio>
#include <mutex>
#include <string>
#include <thread>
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

DWORD GetTestOption(const wchar_t* name, DWORD fallback) {
    DWORD v = 0, size = sizeof(v);
    if (RegGetValueW(HKEY_CURRENT_USER, g_optionsKey.c_str(), name, RRF_RT_REG_DWORD, nullptr, &v, &size) !=
        ERROR_SUCCESS)
        return fallback;
    return v;
}

// 假的方倉助手發音管道：收下文字服務送來的每一則訊息（FANGCANG_SPEECH_PIPE 指到這裡）。
// 符號面板的連線（panel 訊息）留著，SendInsert 從那裡把符號送回文字服務。
class SpeechSink {
public:
    SpeechSink() {
        name_ = L"\\\\.\\pipe\\FangCangTipTest-" + std::to_wstring(GetCurrentProcessId());
        SetEnvironmentVariableW(L"FANGCANG_SPEECH_PIPE", name_.c_str());
        next_ = Create();
        thread_ = std::thread([this] { Serve(); });
    }
    ~SpeechSink() {
        stop_ = true;
        // 連一次讓 ConnectNamedPipe 返回。
        HANDLE h = CreateFileW(name_.c_str(), GENERIC_WRITE, 0, nullptr, OPEN_EXISTING, 0, nullptr);
        if (h != INVALID_HANDLE_VALUE) CloseHandle(h);
        if (thread_.joinable()) thread_.join();
        if (panel_ != INVALID_HANDLE_VALUE) CloseHandle(panel_);
        SetEnvironmentVariableW(L"FANGCANG_SPEECH_PIPE", nullptr);
    }
    // 像方倉助手的符號面板一樣，把符號送回開面板的文字服務。
    bool SendInsert(const std::string& utf8) {
        std::lock_guard<std::mutex> lock(m_);
        if (panel_ == INVALID_HANDLE_VALUE) return false;
        const std::string line = "1\tinsert\t" + utf8 + "\n";
        DWORD n = 0;
        return WriteFile(panel_, line.data(), static_cast<DWORD>(line.size()), &n, nullptr) && n == line.size();
    }
    // 關掉符號面板的連線（像方倉助手換給別的程式時）。
    void DropPanel() {
        std::lock_guard<std::mutex> lock(m_);
        if (panel_ != INVALID_HANDLE_VALUE) {
            DisconnectNamedPipe(panel_);
            CloseHandle(panel_);
            panel_ = INVALID_HANDLE_VALUE;
        }
    }
    // 等到至少收到 atLeast 則（最多 1 秒），再多等一下確定沒有更多，取出全部。
    std::vector<std::string> Take(size_t atLeast) {
        for (int i = 0; i < 100 && Count() < atLeast; ++i) std::this_thread::sleep_for(std::chrono::milliseconds(10));
        std::this_thread::sleep_for(std::chrono::milliseconds(60));
        std::lock_guard<std::mutex> lock(m_);
        std::vector<std::string> out;
        out.swap(msgs_);
        return out;
    }

private:
    HANDLE Create() {
        return CreateNamedPipeW(name_.c_str(), PIPE_ACCESS_DUPLEX, PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT,
                                PIPE_UNLIMITED_INSTANCES, 4096, 16384, 0, nullptr);
    }
    size_t Count() {
        std::lock_guard<std::mutex> lock(m_);
        return msgs_.size();
    }
    void Serve() {
        while (next_ != INVALID_HANDLE_VALUE) {
            HANDLE cur = next_;
            ConnectNamedPipe(cur, nullptr);
            next_ = stop_ ? INVALID_HANDLE_VALUE : Create();
            static char buf[16384];
            DWORD n = 0;
            bool keep = false;
            if (!stop_ && ReadFile(cur, buf, sizeof(buf), &n, nullptr) && n > 0) {
                std::lock_guard<std::mutex> lock(m_);
                msgs_.emplace_back(buf, n);
                if (msgs_.back().rfind("1\tpanel\t", 0) == 0) {
                    if (panel_ != INVALID_HANDLE_VALUE) CloseHandle(panel_);
                    panel_ = cur;
                    keep = true;
                }
            }
            if (!keep) {
                DisconnectNamedPipe(cur);
                CloseHandle(cur);
            }
        }
    }

    std::wstring name_;
    HANDLE next_ = INVALID_HANDLE_VALUE;
    std::atomic<bool> stop_{false};
    std::thread thread_;
    std::mutex m_;
    std::vector<std::string> msgs_;
    HANDLE panel_ = INVALID_HANDLE_VALUE;
};

// 假的 ITfMenu：記下輸入指示器的右鍵選單（InitMenu）加了哪些項目。
class FakeMenu final : public ITfMenu {
public:
    struct Item {
        UINT id;
        DWORD flags;
        std::wstring text;
    };
    std::vector<Item> items;
    STDMETHODIMP QueryInterface(REFIID riid, void** ppv) override {
        if (riid == IID_IUnknown || riid == IID_ITfMenu) {
            *ppv = static_cast<ITfMenu*>(this);
            return S_OK;
        }
        *ppv = nullptr;
        return E_NOINTERFACE;
    }
    STDMETHODIMP_(ULONG) AddRef() override { return 2; }
    STDMETHODIMP_(ULONG) Release() override { return 1; }
    STDMETHODIMP AddMenuItem(UINT uId, DWORD dwFlags, HBITMAP, HBITMAP, const WCHAR* pch, ULONG cch,
                             ITfMenu** ppMenu) override {
        items.push_back({uId, dwFlags, pch ? std::wstring(pch, cch) : std::wstring()});
        if (ppMenu) *ppMenu = nullptr;
        return S_OK;
    }
};

std::string Joined(const std::vector<std::string>& v) {
    std::string s;
    for (const auto& m : v) s += "[" + m + "]";
    return s;
}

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

void SetCtrl(bool down) {
    BYTE ks[256];
    GetKeyboardState(ks);
    ks[VK_CONTROL] = ks[VK_LCONTROL] = down ? 0x80 : 0;
    ks[VK_RCONTROL] = 0;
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

    // 半形（預設）：符號鍵輸出半形。沒在組字時放行，組字中頂字放入半形標點。
    Check(press(VK_OEM_PERIOD) == FALSE && shifted(VK_OEM_1) == FALSE && press(VK_OEM_4) == FALSE,
          "半形時沒在組字的標點放行");
    press('H'); press('Q'); press('I');
    Check(press(VK_OEM_PERIOD) == TRUE, "半形時組字中標點被吃掉");
    Check(store->text == expect + L"我." && composing(), "半形頂字：「我」與「.」進組字區");
    commit();
    expect += L"我.";

    // 半形時 Ctrl＋符號鍵直接打中文標點或全形符號（傳統倉頡的做法）。
    {
        auto ctrlPunct = [&](WPARAM vk) {
            SetCtrl(true);
            int r = press(vk);
            SetCtrl(false);
            return r;
        };
        Check(ctrlPunct(VK_OEM_COMMA) == TRUE && ctrlPunct(VK_OEM_7) == TRUE, "半形時 Ctrl+, Ctrl+' 被吃掉");
        Check(store->text == expect + L"，、" && !composing(), "Ctrl+, Ctrl+' 送出「，、」");
        expect += L"，、";
        SetShift(true);
        Check(ctrlPunct('8') == TRUE, "Ctrl+Shift+8 被吃掉");
        SetShift(false);
        Check(store->text == expect + L"＊" && !composing(), "Ctrl+Shift+8 送出「＊」");
        expect += L"＊";
        Check(ctrlPunct('C') == FALSE, "Ctrl+C 放行");
    }

    // 以下中文標點在全形模式。
    Check(shifted(VK_SPACE) == TRUE, "Shift+空白切到全形");

    // 頂字：組字中打標點，反白的字與標點都進組字區。
    press('H'); press('Q'); press('I');
    Check(press(VK_OEM_COMMA) == TRUE, "組字中標點被吃掉");
    Check(store->text == expect + L"我，" && composing(), "標點頂字：「我」與「，」進組字區");
    commit();
    expect += L"我，";

    // ---- 成語快打模式：連按兩下逗號進出（功能要先在方倉助手打開） ----
    {
        auto pumpFor = [&](int ms) {
            for (int i = 0; i < ms / 10; ++i) {
                MSG msg;
                while (PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE)) {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                std::this_thread::sleep_for(std::chrono::milliseconds(10));
            }
        };
        // 選項在取得焦點時重新讀取。
        ComPtr<ITfThreadMgrEventSink> focusSink;
        tip.As(&focusSink);
        auto reloadOptions = [&]() {
            if (focusSink) focusSink->OnSetFocus(docMgr.Get(), docMgr.Get());
        };
        Check(GetTestOption(L"Idiom", 9) == 9, "成語快打預設關閉");
        Check(press(VK_OEM_COMMA) == TRUE && store->text == expect + L"，" && !composing(),
              "成語快打關閉時逗號直接送出「，」");
        expect += L"，";
        SetTestOption(L"Idiom", 1);
        reloadOptions();
        Check(press(VK_OEM_COMMA) == TRUE, "組字區空的時候單打逗號被吃掉（等第二下）");
        Check(store->text == expect + L"，" && composing(), "「，」先留在組字區");
        Check(press(VK_OEM_COMMA) == TRUE, "第二下逗號被吃掉");
        Check(store->text == expect + L"【成】" && composing(), "連按兩下逗號進入成語快打，組字區顯示【成】");
        Check(windowVisible(), "成語快打模式沒有候選時也顯示候選視窗（標題與提示）");
        press('M');
        press(VK_SPACE);  // 一
        Check(store->text == expect + L"【成】一" && composing(), "打「一」當關鍵字");
        c = candidates();
        Check(!c.empty() && c[0].size() >= 4 && c[0].find(L'一') != std::wstring::npos, "列出含「一」的成語");
        const std::wstring idiom = c.empty() ? L"" : c[0];
        Check(press('1') == TRUE && store->text == expect + idiom && !composing(), "按 1 選成語：直接送出並離開模式");
        expect += idiom;
        Check(press(VK_OEM_COMMA) == TRUE && press(VK_OEM_COMMA) == TRUE && store->text == expect + L"【成】",
              "再連按兩下逗號進入");
        Check(press(VK_OEM_COMMA) == TRUE && press(VK_OEM_COMMA) == TRUE && store->text == expect && !composing(),
              "模式中連按兩下逗號離開");
        Check(press(VK_OEM_COMMA) == TRUE && press(VK_OEM_COMMA) == TRUE && press(VK_ESCAPE) == TRUE &&
                  store->text == expect && !composing(),
              "Esc 也離開成語快打");
        // 只按一下：時間到了送出「，」。
        press(VK_OEM_COMMA);
        pumpFor(900);
        Check(store->text == expect + L"，" && !composing(), "單打的逗號約 0.5 秒後送出");
        expect += L"，";
        // 只按一下就接著打別的鍵：「，」先送出。
        press(VK_OEM_COMMA);
        press(VK_OEM_PERIOD);
        Check(store->text == expect + L"，。", "逗號之後接句號：「，。」");
        expect += L"，。";
        SetTestOption(L"Idiom", 0);

        // ---- 格式轉換模式：連按兩下句點進出 ----
        SetTestOption(L"Convert", 1);
        reloadOptions();
        Check(press(VK_OEM_PERIOD) == TRUE && store->text == expect + L"。" && composing(), "「。」先留在組字區");
        Check(press(VK_OEM_PERIOD) == TRUE && store->text == expect + L"【數】" && composing(),
              "連按兩下句點進入格式轉換，組字區顯示【數】");
        press('1'); press('2'); press('3'); press('4'); press('5');
        Check(store->text == expect + L"【數】12345", "格式轉換模式打的是半形數字");
        c = candidates();
        Check(!c.empty() && c[0] == L"12,345" && c.back() == L"12345", "首選千分位、原樣排最後");
        Check(press(VK_DOWN) == TRUE && press(VK_SPACE) == TRUE && !composing() && c.size() >= 2 &&
                  store->text == expect + c[1],
              "方向鍵選第二個、空白鍵送出並離開");
        expect += c.size() >= 2 ? c[1] : L"";
        press(VK_OEM_PERIOD);
        press(VK_OEM_PERIOD);
        press('3'); shifted('8'); press('4'); shifted(VK_OEM_PLUS); press('5');  // 3*4+5
        Check(store->text == expect + L"【數】3*4+5", "算式：Shift 符號也是半形");
        c = candidates();
        Check(!c.empty() && c[0] == L"17", "計算結果 17 排第一");
        Check(press(VK_RETURN) == TRUE && store->text == expect + L"17" && !composing(), "Enter 送出計算結果");
        expect += L"17";
        press(VK_OEM_PERIOD);
        press(VK_OEM_PERIOD);
        press('T');
        c = candidates();
        Check(!c.empty() && c[0].rfind(L"民國", 0) == 0, "t＝今天，民國年排前面");
        Check(press(VK_ESCAPE) == TRUE && store->text == expect + L"【數】", "Esc 清掉打的字");
        Check(press(VK_ESCAPE) == TRUE && store->text == expect && !composing(), "再按 Esc 離開格式轉換");
        SetTestOption(L"Convert", 0);
        reloadOptions();
        Check(press(VK_OEM_PERIOD) == TRUE && store->text == expect + L"。" && !composing(),
              "格式轉換關閉時句點直接送出「。」");
        expect += L"。";
    }

    // 中文全形模式下單打標點輸出中文標點（組字區是空的：直接送出）。
    press(VK_OEM_PERIOD);
    shifted(VK_OEM_1);   // :
    shifted('1');        // !
    expect += L"。：！";
    Check(store->text == expect, "中文標點：。：！");
    shifted(VK_OEM_4);   // {
    press(VK_OEM_4);     // [
    expect += L"『「";
    Check(store->text == expect, "引號：『「");
    Check(shifted(VK_SPACE) == TRUE, "Shift+空白切回半形");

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
    Check(press(VK_TAB) == FALSE, "沒在組字時放行 Tab");
    press(VK_OEM_3);
    c = candidates();
    Check(press(VK_TAB) == TRUE, "符號表裡 Tab 換分頁");
    auto c2 = candidates();
    Check(!c2.empty() && c2 != c, "換分頁後候選不同");
    // 英文搜尋：' 開頭。
    press(VK_OEM_7);
    for (WPARAM vk : {'H', 'E', 'A', 'R', 'T'}) press(vk);
    c = candidates();
    std::printf("       符號表 'heart：%zu 個，首選 %s\n", c.size(), c.empty() ? "" : Utf8(c[0]).c_str());
    Check(std::find(c.begin(), c.end(), L"♥") != c.end(), "英文搜尋 heart 找得到 ♥");
    Check(store->text == expect + L"符'heart", "英文搜尋的組字區顯示「符'heart」");
    press(VK_ESCAPE);  // 清掉搜尋
    press(VK_ESCAPE);  // 關閉符號表
    Check(store->text == expect && !composing(), "Esc 兩次關閉符號表");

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

    // ---- 打字時發音：文字服務把要唸的字送到方倉助手的管道 ----
    {
        SpeechSink sink;
        auto said = [&](const wchar_t* kind, const std::wstring& text) {
            return "1\t" + Utf8(kind) + "\t" + Utf8(text);
        };
        auto ctrlAlt = [&](WPARAM vk) {
            SetCtrlAlt(true);
            int r = press(vk);
            SetCtrlAlt(false);
            return r;
        };
        // 預設關閉：什麼都不送。
        Check(SUCCEEDED(tip->ActivateEx(threadMgr.Get(), tid, 0)), "發音測試：啟用");
        press('H'); press('Q'); press('I'); press(VK_SPACE); commit();
        expect += L"我";
        Check(sink.Take(0).empty(), "發音預設關閉，不送任何訊息");

        SetTestOption(L"Speech", 1);
        SetTestOption(L"SpeakOnSelect", 1);
        SetTestOption(L"SpeakOnBrowse", 1);
        tmSink->OnSetFocus(docMgr.Get(), docMgr.Get());
        press('H'); press('Q'); press('I'); press(VK_SPACE);
        std::vector<std::string> m = sink.Take(1);
        Check(m.size() == 1 && m[0] == said(L"select", L"我"), "選字時唸「我」");
        press('S'); press('U'); press(VK_RIGHT);
        m = sink.Take(1);
        std::printf("       %s\n", Joined(m).c_str());
        Check(m.size() == 1 && m[0] == said(L"browse", L"己"), "候選游標移到「己」時唸「己」");
        press(VK_SPACE);
        m = sink.Take(1);
        Check(m.size() == 1 && m[0] == said(L"select", L"己"), "選「己」後唸「己」");
        press(VK_RETURN);
        m = sink.Take(1);
        Check(m.size() == 1 && m[0] == said(L"commit", L"我己"), "送出時唸整段「我己」");
        press(VK_ESCAPE);
        expect += L"我己";
        press('X'); press('Y'); press(VK_RETURN);
        expect += L"xy";
        Check(store->text == expect && sink.Take(0).empty(), "英文不唸");

        // 中英切換。
        tapShift();
        m = sink.Take(1);
        Check(m.size() == 1 && m[0] == said(L"mode", L"英文"), "切到英文時唸「英文」");
        tapShift();
        m = sink.Take(1);
        Check(m.size() == 1 && m[0] == said(L"mode", L"中文"), "切回中文時唸「中文」");

        // 快捷鍵 Ctrl+Alt+' 切換（寫回登錄），關閉後不唸。
        Check(ctrlAlt(VK_OEM_7) == TRUE, "Ctrl+Alt+' 被吃掉");
        m = sink.Take(1);
        Check(m.size() == 1 && m[0] == said(L"toggle", L"發音關") && GetTestOption(L"Speech", 9) == 0,
              "快捷鍵關閉發音、唸「發音關」並寫回登錄");
        press('H'); press('Q'); press('I'); press(VK_SPACE); commit();
        expect += L"我";
        Check(sink.Take(0).empty(), "關閉後不唸");
        Check(ctrlAlt(VK_OEM_7) == TRUE, "再按一次 Ctrl+Alt+'");
        m = sink.Take(1);
        Check(m.size() == 1 && m[0] == said(L"toggle", L"發音開") && GetTestOption(L"Speech", 9) == 1,
              "快捷鍵打開發音、唸「發音開」");
        Check(store->text == expect, "快捷鍵不影響文件");

        // 只開「送出時」：選字不唸。組字區關閉時選字即送出，只開「選字時」也會唸。
        SetTestOption(L"SpeakOnSelect", 0);
        SetTestOption(L"SpeakOnBrowse", 0);
        tmSink->OnSetFocus(docMgr.Get(), docMgr.Get());
        press('H'); press('Q'); press('I'); press(VK_SPACE);
        Check(sink.Take(0).empty(), "沒開「選字時」就不在選字時唸");
        commit();
        expect += L"我";
        m = sink.Take(1);
        Check(m.size() == 1 && m[0] == said(L"commit", L"我"), "送出時唸");

        // 換快捷鍵、不使用快捷鍵。
        SetTestOption(L"SpeechHotkey", 0);
        tmSink->OnSetFocus(docMgr.Get(), docMgr.Get());
        Check(ctrlAlt(VK_OEM_7) == FALSE && sink.Take(0).empty(), "快捷鍵設為不使用時放行 Ctrl+Alt+'");
        SetTestOption(L"SpeechHotkey", 4);
        tmSink->OnSetFocus(docMgr.Get(), docMgr.Get());
        SetShift(true);
        BYTE ks[256];
        GetKeyboardState(ks);
        ks[VK_CONTROL] = ks[VK_LCONTROL] = 0x80;
        SetKeyboardState(ks);
        const int f12 = press(VK_F12);
        SetShift(false);
        m = sink.Take(1);
        Check(f12 == TRUE && m.size() == 1 && m[0] == said(L"toggle", L"發音關"), "Ctrl+Shift+F12 也可以設成快捷鍵");
        SetTestOption(L"SpeechHotkey", 1);

        // 工作列輸入指示器的右鍵選單（FANGCANG_TEST_MENU 指定要執行的項目，不顯示選單）。
        {
            ComPtr<ITfLangBarItemMgr> lbMgr;
            ComPtr<ITfLangBarItem> lbItem;
            ComPtr<ITfLangBarItemButton> button;
            const bool found = SUCCEEDED(threadMgr.As(&lbMgr)) &&
                               SUCCEEDED(lbMgr->GetItem(GUID_LBI_INPUTMODE, &lbItem)) &&
                               SUCCEEDED(lbItem.As(&button));
            Check(found, "找得到輸入指示器的中英按鈕");
            auto menuCommand = [&](const wchar_t* id) {
                SetEnvironmentVariableW(L"FANGCANG_TEST_MENU", id);
                const bool ok = found && SUCCEEDED(button->OnClick(TF_LBI_CLK_RIGHT, POINT{100, 100}, nullptr));
                SetEnvironmentVariableW(L"FANGCANG_TEST_MENU", nullptr);
                return ok;
            };
            Check(menuCommand(L"3") && GetTestOption(L"Speech", 9) == 1, "右鍵選單打開發音（寫回登錄）");
            m = sink.Take(1);
            Check(m.size() == 1 && m[0] == said(L"toggle", L"發音開"), "右鍵選單切換發音時唸「發音開」");
            Check(menuCommand(L"1"), "右鍵選單切到英文");
            m = sink.Take(1);
            Check(m.size() == 1 && m[0] == said(L"mode", L"英文") &&
                      readCompartment(GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION) == 0,
                  "右鍵選單切到英文：唸「英文」、compartment 同步");
            menuCommand(L"1");
            sink.Take(1);
            Check(menuCommand(L"2") &&
                      readCompartment(GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION) == (kNative | kFull),
                  "右鍵選單切到全形");
            menuCommand(L"2");
            Check(readCompartment(GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION) == kNative, "右鍵選單切回半形");
            Check(menuCommand(L"5"), "右鍵選單：發音設定");
            m = sink.Take(1);
            Check(m.size() == 1 && m[0] == "1\topen\tspeech", "發音設定經管道請方倉助手開視窗");
            Check(menuCommand(L"4"), "右鍵選單：方倉助手");
            m = sink.Take(1);
            Check(m.size() == 1 && m[0] == "1\topen\tsettings", "方倉助手經管道請它開主視窗");
            Check(menuCommand(L"0") && sink.Take(0).empty(), "選單按 Esc（沒選任何項目）什麼都不做");

            // 系統代為顯示選單的路徑：GetInfo 要有 BTN_MENU、InitMenu 列出項目、OnMenuSelect 執行。
            TF_LANGBARITEMINFO info{};
            Check(found && SUCCEEDED(lbItem->GetInfo(&info)) && (info.dwStyle & TF_LBI_STYLE_BTN_MENU) &&
                      (info.dwStyle & TF_LBI_STYLE_BTN_BUTTON),
                  "中英按鈕同時是按鈕與選單（輸入指示器才會處理右鍵）");
            FakeMenu fm;
            Check(found && SUCCEEDED(button->InitMenu(&fm)) && fm.items.size() == 8 && fm.items[0].text == L"中文" &&
                      (fm.items[0].flags & TF_LBMENUF_CHECKED) && fm.items[2].text == L"打字發音" &&
                      (fm.items[2].flags & TF_LBMENUF_CHECKED) && (fm.items[4].flags & TF_LBMENUF_SEPARATOR) &&
                      fm.items[5].text == L"符號面板…" && fm.items[7].text == L"發音設定…",
                  "InitMenu 列出中文（勾選）、全形、打字發音（勾選）、打繁出簡、分隔線、符號面板、方倉助手、發音設定");
            Check(fm.items.size() == 8 && fm.items[3].text == L"打繁出簡" && !(fm.items[3].flags & TF_LBMENUF_CHECKED),
                  "右鍵選單的打繁出簡（預設關閉，未勾選）；成語快打、格式轉換沒開不列出");
            Check(found && fm.items.size() == 8 && SUCCEEDED(button->OnMenuSelect(fm.items[6].id)), "OnMenuSelect：方倉助手");
            m = sink.Take(1);
            Check(m.size() == 1 && m[0] == "1\topen\tsettings", "從系統選單選方倉助手也會請它開主視窗");

            // ---- 打繁出簡：右鍵選單開關（沒有快捷鍵） ----
            auto buttonText = [&]() {
                BSTR t = nullptr;
                std::wstring r;
                if (found && SUCCEEDED(button->GetText(&t)) && t) r = t;
                SysFreeString(t);
                return r;
            };
            Check(GetTestOption(L"Simplified", 9) == 9 && buttonText() == L"中", "打繁出簡預設關閉");
            Check(menuCommand(L"8") && GetTestOption(L"Simplified", 0) == 1, "右鍵選單打開打繁出簡（寫回登錄）");
            m = sink.Take(1);
            Check(m.size() == 1 && m[0] == said(L"mode", L"打繁出簡開"), "切換時唸「打繁出簡開」");
            Check(buttonText() == L"简", "打繁出簡時中英按鈕顯示「简」");
            press('H'); press('Q'); press('I'); press(VK_SPACE);
            press('O'); press('A'); press('N'); press(VK_SPACE);
            Check(store->text == expect + L"我们" && composing(), "組字區顯示簡體「我们」");
            commit();
            expect += L"我们";
            m = sink.Take(1);
            Check(store->text == expect && m.size() == 1 && m[0] == said(L"commit", L"我们"), "送出簡體「我们」");
            FakeMenu fm2;
            Check(found && SUCCEEDED(button->InitMenu(&fm2)) && fm2.items.size() == 8 &&
                      (fm2.items[3].flags & TF_LBMENUF_CHECKED),
                  "右鍵選單的打繁出簡打勾");
            tmSink->OnSetFocus(docMgr.Get(), docMgr.Get());
            Check(buttonText() == L"简", "換焦點後仍是打繁出簡（設定存在登錄）");
            Check(menuCommand(L"8") && GetTestOption(L"Simplified", 1) == 0, "再選一次關閉打繁出簡");
            m = sink.Take(1);
            Check(m.size() == 1 && m[0] == said(L"mode", L"打繁出簡關") && buttonText() == L"中", "關閉後顯示「中」");
            press('O'); press('A'); press('N'); press(VK_SPACE);
            commit();
            expect += L"們";
            sink.Take(1);
            Check(store->text == expect, "關閉後送出繁體「們」");

            // ---- 格式轉換：功能打開後右鍵選單可進出模式，中英按鈕顯示「數」 ----
            SetTestOption(L"Convert", 1);
            tmSink->OnSetFocus(docMgr.Get(), docMgr.Get());
            FakeMenu fm3;
            Check(found && SUCCEEDED(button->InitMenu(&fm3)) && fm3.items.size() == 9 &&
                      fm3.items[3].text == L"進入格式轉換" && !(fm3.items[3].flags & TF_LBMENUF_CHECKED),
                  "格式轉換打開後右鍵選單列出「進入格式轉換」");
            Check(menuCommand(L"9") && store->text == expect + L"【數】" && composing(), "右鍵選單進入格式轉換");
            m = sink.Take(1);
            Check(m.size() == 1 && m[0] == said(L"mode", L"格式轉換開始") && buttonText() == L"數",
                  "進入時唸「格式轉換開始」、中英按鈕顯示「數」");
            FakeMenu fm4;
            Check(found && SUCCEEDED(button->InitMenu(&fm4)) && fm4.items.size() == 9 &&
                      fm4.items[3].text == L"結束格式轉換" && (fm4.items[3].flags & TF_LBMENUF_CHECKED),
                  "模式中選單項目變成「結束格式轉換」並打勾");
            Check(menuCommand(L"9") && store->text == expect && !composing(), "右鍵選單結束格式轉換");
            m = sink.Take(1);
            Check(m.size() == 1 && m[0] == said(L"mode", L"格式轉換結束") && buttonText() == L"中",
                  "結束時唸「格式轉換結束」、按鈕恢復「中」");
            SetTestOption(L"Convert", 0);
            tmSink->OnSetFocus(docMgr.Get(), docMgr.Get());
        }
        // ---- 符號面板：Ctrl+` 連上方倉助手，助手送回的符號由文字服務送出 ----
        {
            auto ctrlKey = [&](WPARAM vk) {
                SetCtrl(true);
                int r = press(vk);
                SetCtrl(false);
                return r;
            };
            // 等方倉助手送回的符號經訊息視窗、edit session 進到文件。
            auto pumpUntil = [&](const std::wstring& want) {
                for (int i = 0; i < 100 && store->text != want; ++i) {
                    MSG msg;
                    while (PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE)) {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                    std::this_thread::sleep_for(std::chrono::milliseconds(10));
                }
                return store->text == want;
            };
            Check(ctrlKey(VK_OEM_3) == FALSE, "沒開符號表時放行 Ctrl+`");
            Check(!sink.SendInsert("x"), "還沒開符號面板");
            press(VK_OEM_3);
            Check(ctrlKey(VK_OEM_3) == TRUE, "符號表裡 Ctrl+` 開符號面板");
            m = sink.Take(1);
            Check(m.size() == 1 && m[0].rfind("1\tpanel\t", 0) == 0, "請方倉助手開符號面板（帶游標位置）");
            press(VK_OEM_7);
            for (WPARAM vk : {'H', 'E', 'A', 'R', 'T'}) press(vk);
            m = sink.Take(1);
            const std::string searchHead = "1\tsymstate\t" + Utf8(L"搜尋") + "\x1f";
            Check(!m.empty() && m.back().rfind(searchHead, 0) == 0 && m.back().find(Utf8(L"\u2665")) != std::string::npos,
                  "在原程式打的搜尋同步到面板");
            press(VK_ESCAPE);
            m = sink.Take(1);
            Check(m.size() == 1 && m[0] == "1\tsymstate\t", "清掉搜尋時面板的搜尋也清掉");
            press(VK_ESCAPE);
            Check(store->text == expect && !composing(), "Esc 關閉符號表（面板留著）");
            Check(sink.SendInsert(Utf8(L"\u2603")), "方倉助手送回 ☃");
            expect += L"\u2603";
            Check(pumpUntil(expect), "面板送回的符號送進文件");
            Check(sink.SendInsert(Utf8(L"\U0001F44D\U0001F3FC")), "方倉助手送回 👍🏼");
            expect += L"\U0001F44D\U0001F3FC";
            Check(pumpUntil(expect), "emoji 序列整段送出");
            Check(sink.SendInsert("bad\x07"), "方倉助手送回不合格的字串");
            Check(!pumpUntil(expect + L"bad"), "不合格的字串不送出");
            sink.DropPanel();
            std::this_thread::sleep_for(std::chrono::milliseconds(50));
            Check(!sink.SendInsert("x"), "方倉助手關掉連線");
            press(VK_OEM_3);
            Check(ctrlKey(VK_OEM_3) == TRUE, "再開一次符號面板");
            m = sink.Take(1);
            Check(m.size() == 1 && m[0].rfind("1\tpanel\t", 0) == 0, "重新連上方倉助手");
            press(VK_ESCAPE);
        }
        SetTestOption(L"Speech", 0);
        Check(SUCCEEDED(tip->Deactivate()) && store->text == expect, "發音測試結束");
    }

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

        // ---- 中英切換鍵改成 Caps Lock（選項 ToggleKey = 1）----
        {
            SetTestOption(L"ToggleKey", 1);
            SetEnvironmentVariableW(L"FANGCANG_TEST_CAPS_RESTORE", L"0");
            tmSink->OnSetFocus(docMgr.Get(), docMgr.Get());
            const auto conv = [&]() { return readCompartment(GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION); };
            const auto restores = [&]() {
                wchar_t b[32] = L"";
                GetEnvironmentVariableW(L"FANGCANG_TEST_CAPS_RESTORE", b, ARRAYSIZE(b));
                return wcstoul(b, nullptr, 10);
            };
            const auto setCaps = [&](bool on) {
                BYTE ks[256];
                GetKeyboardState(ks);
                ks[VK_CAPITAL] = on ? 1 : 0;
                SetKeyboardState(ks);
            };
            // 模擬系統：按下 Caps Lock 時大寫鎖定先切換，再把按鍵交給輸入法。
            // 回傳放開是否被吃掉；被吃掉時輸入法會補送一次 Caps Lock，這裡照樣把大寫鎖定關回去。
            const auto capsDown = [&]() {
                BYTE ks[256];
                GetKeyboardState(ks);
                ks[VK_CAPITAL] ^= 1;
                SetKeyboardState(ks);
                BOOL a = TRUE, b = TRUE;
                keys->OnTestKeyDown(context.Get(), VK_CAPITAL, 0, &a);
                keys->OnKeyDown(context.Get(), VK_CAPITAL, 0, &b);
                return a == FALSE && b == FALSE;
            };
            const auto capsUp = [&]() {
                const unsigned long before = restores();
                BOOL testUp = FALSE, up = FALSE;
                keys->OnTestKeyUp(context.Get(), VK_CAPITAL, 0, &testUp);
                if (testUp) keys->OnKeyUp(context.Get(), VK_CAPITAL, 0, &up);
                if (restores() != before) setCaps(false);
                return testUp && up;
            };
            const auto tapCaps = [&]() {
                const bool downPassed = capsDown();
                return downPassed && capsUp();
            };
            setCaps(false);
            const unsigned long r0 = restores();
            Check(tapCaps() && conv() == 0, "單按 Caps Lock 切到英文，放開被吃掉");
            Check(restores() == r0 + 1 && !(GetKeyState(VK_CAPITAL) & 1), "切換後補送 Caps Lock，大寫鎖定維持關閉");
            Check(press('A') == FALSE, "英文模式放行字母");
            Check(!tapShift() && conv() == 0, "切換鍵是 Caps Lock 時，單按 Shift 不切換");
            Check(tapCaps() && conv() == kNative && restores() == r0 + 2, "再按一次 Caps Lock 回到中文");
            press('A');
            Check(composing(), "打了一碼");
            Check(tapCaps() && store->text == expect + L"a" && !composing() && conv() == 0,
                  "組字中按 Caps Lock：打到一半的碼當英文送出，切到英文");
            expect += L"a";
            tapCaps();
            Check(conv() == kNative, "回到中文");

            // Shift+Caps Lock：照系統原本的大寫鎖定，中英不變。
            const unsigned long r1 = restores();
            SetShift(true);
            const bool shiftCapsDown = capsDown();
            SetShift(false);  // 會把大寫鎖定清掉，重設回來
            setCaps(true);
            Check(shiftCapsDown && !capsUp() && conv() == kNative && restores() == r1 && (GetKeyState(VK_CAPITAL) & 1),
                  "Shift+Caps Lock 打開大寫鎖定、不切換中英");
            Check(press('A') == FALSE && !composing(), "大寫鎖定開著時，中文模式的字母放行（打英文大寫）");
            // 大寫鎖定開著時單按 Caps Lock：關掉大寫鎖定，不切換。
            Check(!tapCaps() && conv() == kNative && restores() == r1 && !(GetKeyState(VK_CAPITAL) & 1),
                  "大寫鎖定開著時按 Caps Lock 只關掉大寫鎖定");

            // Caps Lock 按著時按了別的鍵：不切換。
            capsDown();
            press('B');
            Check(!capsUp() && conv() == kNative, "Caps Lock+B 之後放開不切換");
            setCaps(false);
            // 按住不放（自動重複）只算一次。
            capsDown();
            BOOL rep = FALSE;
            keys->OnTestKeyDown(context.Get(), VK_CAPITAL, 0x40000000, &rep);
            keys->OnKeyDown(context.Get(), VK_CAPITAL, 0x40000000, &rep);
            Check(capsUp() && conv() == 0, "按住 Caps Lock 不放，放開時切換一次");
            tapCaps();
            Check(conv() == kNative, "回到中文");

            // 切換鍵改回 Shift：Caps Lock 照系統原本的行為。
            SetTestOption(L"ToggleKey", 0);
            tmSink->OnSetFocus(docMgr.Get(), docMgr.Get());
            const unsigned long r2 = restores();
            Check(!tapCaps() && conv() == kNative && restores() == r2, "切換鍵是 Shift 時 Caps Lock 不切換");
            setCaps(false);
            Check(tapShift() && conv() == 0, "切換鍵改回 Shift 後單按 Shift 切換");
            tapShift();
            SetEnvironmentVariableW(L"FANGCANG_TEST_CAPS_RESTORE", nullptr);
        }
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


// ---- 商店程式（AppContainer）：在 AppContainer 裡打字，檢查發音訊息送得到方倉助手、選項讀得到 ----

// 子行程（在 AppContainer 裡）：啟用文字服務，打「我」送出。結束代碼：
// 0 成功；1 送出的字不對；2 讀不到 HKCU 的選項；8 TSF 或文字服務無法啟用。
int AppContainerChild(DllGetClassObjectFn getClassObject) {
    int result = 0;
    DWORD v = 0, size = sizeof(v);
    if (RegGetValueW(HKEY_CURRENT_USER, g_optionsKey.c_str(), L"Speech", RRF_RT_REG_DWORD, nullptr, &v, &size) !=
            ERROR_SUCCESS ||
        v != 1)
        result |= 2;
    ComPtr<ITfThreadMgr> threadMgr;
    TfClientId appClientId = TF_CLIENTID_NULL;
    if (FAILED(CoCreateInstance(CLSID_TF_ThreadMgr, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&threadMgr))) ||
        FAILED(threadMgr->Activate(&appClientId)))
        return result | 8;
    TextStore* store = new TextStore();
    ComPtr<ITfDocumentMgr> docMgr;
    ComPtr<ITfContext> context;
    TfEditCookie ec = 0;
    HRESULT hr = threadMgr->CreateDocumentMgr(&docMgr);
    if (SUCCEEDED(hr)) hr = docMgr->CreateContext(appClientId, 0, static_cast<ITextStoreACP*>(store), &context, &ec);
    if (SUCCEEDED(hr)) hr = docMgr->Push(context.Get());
    if (SUCCEEDED(hr)) hr = threadMgr->SetFocus(docMgr.Get());
    ComPtr<IClassFactory> factory;
    ComPtr<ITfTextInputProcessorEx> tip;
    ComPtr<ITfClientId> clientIdMgr;
    TfClientId tid = TF_CLIENTID_NULL;
    if (SUCCEEDED(hr)) hr = getClassObject(CLSID_FangCang, IID_PPV_ARGS(&factory));
    if (SUCCEEDED(hr)) hr = factory->CreateInstance(nullptr, IID_PPV_ARGS(&tip));
    if (SUCCEEDED(hr) && SUCCEEDED(threadMgr.As(&clientIdMgr))) clientIdMgr->GetClientId(CLSID_FangCang, &tid);
    if (SUCCEEDED(hr)) hr = tip->ActivateEx(threadMgr.Get(), tid, 0);
    if (FAILED(hr)) {
        store->Release();
        return result | 8;
    }
    ComPtr<ITfKeyEventSink> keys;
    tip.As(&keys);
    for (WPARAM vk : {WPARAM('H'), WPARAM('Q'), WPARAM('I'), WPARAM(VK_SPACE), WPARAM(VK_RETURN)}) {
        BOOL eaten = FALSE;
        keys->OnTestKeyDown(context.Get(), vk, 0, &eaten);
        keys->OnKeyDown(context.Get(), vk, 0, &eaten);
    }
    if (store->text != L"我") result |= 1;
    tip->Deactivate();
    keys.Reset();
    tip.Reset();
    factory.Reset();
    docMgr->Pop(TF_POPF_ALL);
    context.Reset();
    docMgr.Reset();
    threadMgr->Deactivate();
    store->Release();
    return result;
}

bool RunHidden(std::wstring cmd, DWORD wait, DWORD* code) {
    STARTUPINFOW si = {sizeof(si)};
    PROCESS_INFORMATION pi = {};
    if (!CreateProcessW(nullptr, cmd.data(), nullptr, nullptr, FALSE, CREATE_NO_WINDOW, nullptr, nullptr, &si, &pi))
        return false;
    WaitForSingleObject(pi.hProcess, wait);
    if (code) GetExitCodeProcess(pi.hProcess, code);
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
    return true;
}

// 父行程：複製測試程式到暫存資料夾（授權 AppContainer 讀取），啟動測試用的方倉助手
// （發音寫進記錄檔、不出聲），再以 AppContainer 執行子行程。
void TestAppContainerSpeech() {
    wchar_t helper[MAX_PATH];
    DWORD n = GetEnvironmentVariableW(L"FANGCANG_HELPER", helper, MAX_PATH);
    if (n == 0 || n >= MAX_PATH) {
        std::printf("       （沒有設定 FANGCANG_HELPER，略過商店程式的發音測試）\n");
        return;
    }
    if (FindWindowW(L"FangCangHelperWnd", nullptr)) {
        std::printf("       （方倉助手正在執行，略過商店程式的發音測試）\n");
        return;
    }
    wchar_t tmp[MAX_PATH];
    GetTempPathW(MAX_PATH, tmp);
    const std::wstring dir = std::wstring(tmp) + L"FangCangAppContainerTest";
    const std::wstring log = std::wstring(tmp) + L"FangCangAppContainerTest-speech.log";
    CreateDirectoryW(dir.c_str(), nullptr);
    CreateDirectoryW((dir + L"\\data").c_str(), nullptr);
    DeleteFileW(log.c_str());
    bool copied = CopyFileW((g_exeDir + L"FangCangTipTest.exe").c_str(), (dir + L"\\FangCangTipTest.exe").c_str(), FALSE) &&
                  CopyFileW((g_exeDir + L"FangCang.dll").c_str(), (dir + L"\\FangCang.dll").c_str(), FALSE) &&
                  CopyFileW((g_exeDir + L"data\\system.fcd").c_str(), (dir + L"\\data\\system.fcd").c_str(), FALSE);
    DWORD code = 1;
    copied = copied && RunHidden(L"icacls \"" + dir + L"\" /grant *S-1-15-2-1:(OI)(CI)RX /T /Q", 30000, &code) && code == 0;
    Check(copied, "商店程式測試：準備可讓 AppContainer 讀取的資料夾");
    if (!copied) return;

    SetTestOption(L"Speech", 1);
    // 測試用的方倉助手：發音寫進記錄檔，使用者資料放暫存資料夾。
    SetEnvironmentVariableW(L"FANGCANG_SPEECH_LOG", log.c_str());
    std::wstring cmd = L"\"" + std::wstring(helper) + L"\" --background --user-dir \"" + dir + L"\\user\" --system \"" + dir +
                       L"\\data\\system.fcd\"";
    STARTUPINFOW si = {sizeof(si)};
    PROCESS_INFORMATION helperPi = {};
    const bool helperStarted =
        CreateProcessW(nullptr, cmd.data(), nullptr, nullptr, FALSE, 0, nullptr, nullptr, &si, &helperPi) != FALSE;
    SetEnvironmentVariableW(L"FANGCANG_SPEECH_LOG", nullptr);
    Check(helperStarted, "商店程式測試：啟動方倉助手");
    if (!helperStarted) return;
    Sleep(1500);  // 等方倉助手建立管道

    const wchar_t* profile = L"FangCang.TipTest";
    PSID sid = nullptr;
    HRESULT hr = CreateAppContainerProfile(profile, L"FangCang TipTest", L"FangCang TipTest", nullptr, 0, &sid);
    if (hr == HRESULT_FROM_WIN32(ERROR_ALREADY_EXISTS)) hr = DeriveAppContainerSidFromAppContainerName(profile, &sid);
    DWORD childCode = 99;
    if (SUCCEEDED(hr)) {
        SECURITY_CAPABILITIES caps = {};
        caps.AppContainerSid = sid;
        SIZE_T attrSize = 0;
        InitializeProcThreadAttributeList(nullptr, 1, 0, &attrSize);
        std::vector<BYTE> attrBuf(attrSize);
        auto* attrs = reinterpret_cast<LPPROC_THREAD_ATTRIBUTE_LIST>(attrBuf.data());
        STARTUPINFOEXW six = {};
        six.StartupInfo.cb = sizeof(six);
        if (InitializeProcThreadAttributeList(attrs, 1, 0, &attrSize) &&
            UpdateProcThreadAttribute(attrs, 0, PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, &caps, sizeof(caps),
                                      nullptr, nullptr)) {
            six.lpAttributeList = attrs;
            std::wstring child = L"\"" + dir + L"\\FangCangTipTest.exe\" --appcontainer-child";
            PROCESS_INFORMATION pi = {};
            if (CreateProcessW(nullptr, child.data(), nullptr, nullptr, FALSE,
                               EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW, nullptr, dir.c_str(),
                               &six.StartupInfo, &pi)) {
                WaitForSingleObject(pi.hProcess, 30000);
                GetExitCodeProcess(pi.hProcess, &childCode);
                CloseHandle(pi.hThread);
                CloseHandle(pi.hProcess);
            }
            DeleteProcThreadAttributeList(attrs);
        }
        FreeSid(sid);
    }
    std::printf("       AppContainer 子行程結束代碼：%lu\n", childCode);
    Check(childCode != 99 && !(childCode & 8), "商店程式測試：在 AppContainer 裡啟用文字服務");
    Check(childCode != 99 && !(childCode & 2), "AppContainer 讀得到 HKCU 的方倉選項");
    Check(childCode == 0, "AppContainer 裡打字送出「我」");

    // 等方倉助手處理完，再讀記錄檔。
    std::string spoken;
    for (int i = 0; i < 30 && spoken.empty(); ++i) {
        Sleep(100);
        HANDLE h = CreateFileW(log.c_str(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, nullptr, OPEN_EXISTING, 0, nullptr);
        if (h == INVALID_HANDLE_VALUE) continue;
        char buf[256];
        DWORD got = 0;
        if (ReadFile(h, buf, sizeof(buf), &got, nullptr)) spoken.assign(buf, got);
        CloseHandle(h);
    }
    std::printf("       方倉助手收到：%s\n", spoken.c_str());
    Check(spoken.find(Utf8(L"我")) != std::string::npos, "AppContainer 裡送出的字，方倉助手收到並要唸");

    TerminateProcess(helperPi.hProcess, 0);
    WaitForSingleObject(helperPi.hProcess, 5000);
    CloseHandle(helperPi.hThread);
    CloseHandle(helperPi.hProcess);
    DeleteAppContainerProfile(profile);
    SetTestOption(L"Speech", 0);
}

}  // namespace

int wmain(int argc, wchar_t** argv) {
    const bool acChild = argc > 1 && wcscmp(argv[1], L"--appcontainer-child") == 0;
    if (!acChild) {
        SetConsoleOutputCP(CP_UTF8);
        AddVectoredExceptionHandler(1, ShowDebugStrings);
    }
    if (FAILED(CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED))) return 2;
    if (acChild) {
        // 選項機碼與使用者資料夾沿用父行程的環境變數。
        wchar_t buf[256];
        DWORD n = GetEnvironmentVariableW(L"FANGCANG_OPTIONS_KEY", buf, ARRAYSIZE(buf));
        if (n > 0 && n < ARRAYSIZE(buf)) g_optionsKey = buf;
        wchar_t path[MAX_PATH];
        GetModuleFileNameW(nullptr, path, MAX_PATH);
        std::wstring dll(path);
        dll = dll.substr(0, dll.find_last_of(L'\\') + 1) + L"FangCang.dll";
        HMODULE mod = LoadLibraryW(dll.c_str());
        auto gco = mod ? reinterpret_cast<DllGetClassObjectFn>(GetProcAddress(mod, "DllGetClassObject")) : nullptr;
        const int r = gco ? AppContainerChild(gco) : 8;
        CoUninitialize();
        return r;
    }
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
    TestAppContainerSpeech();

    CleanupTestEnvironment();
    CoUninitialize();
    std::printf("\n%s（%d 項失敗）\n", g_failures ? "測試失敗" : "全部通過", g_failures);
    return g_failures ? 1 : 0;
}
