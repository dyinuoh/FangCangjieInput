// SPDX-License-Identifier: GPL-3.0-or-later
#include "CoreEngine.h"

#include <dwrite_2.h>
#include <wrl/client.h>

#include <new>

#include "Globals.h"
#include "Log.h"
#include "UserStore.h"

namespace fc {
namespace {

// 程序內所有文字服務實例共用一份詞庫。
INIT_ONCE g_dictOnce = INIT_ONCE_STATIC_INIT;
FcDict* g_dict = nullptr;

// 詞庫檔大小上限，防止讀到異常大的檔案。
constexpr LONGLONG kMaxDictBytes = 64LL * 1024 * 1024;

std::wstring ModuleDirectory() {
    wchar_t path[MAX_PATH * 2];
    DWORD n = GetModuleFileNameW(g_hInst, path, ARRAYSIZE(path));
    if (n == 0 || n >= ARRAYSIZE(path)) return {};
    std::wstring s(path, n);
    size_t slash = s.find_last_of(L"\\/");
    return slash == std::wstring::npos ? std::wstring() : s.substr(0, slash + 1);
}

// 詞庫以唯讀記憶體對映載入、不複製：各行程對映同一個檔案時共用實體記憶體。
// 對映一直保留到 DLL 卸載（ReleaseSharedDict）。
HANDLE g_dictMapping = nullptr;
const void* g_dictView = nullptr;

FcDict* LoadDictFromFile(const std::wstring& file) {
    // FILE_SHARE_DELETE：讓安裝程式更新時能把使用中的詞庫改名。
    HANDLE h = CreateFileW(file.c_str(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_DELETE, nullptr, OPEN_EXISTING,
                           FILE_ATTRIBUTE_NORMAL, nullptr);
    if (h == INVALID_HANDLE_VALUE) {
        LogF(L"無法開啟詞庫 %s（錯誤 %lu）", file.c_str(), GetLastError());
        return nullptr;
    }
    FcDict* dict = nullptr;
    LARGE_INTEGER size{};
    if (GetFileSizeEx(h, &size) && size.QuadPart > 0 && size.QuadPart <= kMaxDictBytes) {
        HANDLE map = CreateFileMappingW(h, nullptr, PAGE_READONLY, 0, 0, nullptr);
        if (map) {
            const void* view = MapViewOfFile(map, FILE_MAP_READ, 0, 0, 0);
            if (view) {
                dict = fc_dict_open_static(static_cast<const uint8_t*>(view),
                                           static_cast<size_t>(size.QuadPart));
            }
            if (dict) {
                g_dictMapping = map;
                g_dictView = view;
            } else {
                if (view) UnmapViewOfFile(view);
                CloseHandle(map);
            }
        }
    }
    CloseHandle(h);
    if (!dict) LogF(L"詞庫 %s 無效或損毀", file.c_str());
    return dict;
}

// 使用者選項：HKCU\Software\FangCang 下的 DWORD 值（沒有設定就用預設值）。
// 環境變數 FANGCANG_OPTIONS_KEY 可改用別的機碼（整合測試用，不受使用者自己的設定影響）。
std::wstring OptionsKey() {
    wchar_t key[256] = L"Software\\FangCang";
    DWORD n = GetEnvironmentVariableW(L"FANGCANG_OPTIONS_KEY", key, ARRAYSIZE(key));
    if (n == 0 || n >= ARRAYSIZE(key)) wcscpy_s(key, L"Software\\FangCang");
    return key;
}

void ApplyUserOptions(FcEngine* e) {
    const std::wstring key = OptionsKey();
    static const struct {
        const wchar_t* name;
        uint32_t option;
    } kOptions[] = {
        {L"Preedit", FC_OPT_PREEDIT},
        {L"Association", FC_OPT_ASSOCIATION},
        {L"WordRule", FC_OPT_WORD_RULE},
        {L"CharFirst", FC_OPT_CHAR_FIRST},
        {L"Learning", FC_OPT_LEARNING},
        {L"Tables", FC_OPT_TABLES},
        {L"Quick", FC_OPT_QUICK},
        {L"Idiom", FC_OPT_IDIOM},
        {L"IdiomPrefixOnly", FC_OPT_IDIOM_PREFIX_ONLY},
        {L"Simplified", FC_OPT_SIMPLIFIED},
        {L"SimplifiedTwPhrases", FC_OPT_TW_PHRASES},
        {L"SimplifiedShowTrad", FC_OPT_SHOW_TRAD},
        {L"CtrlPunct", FC_OPT_CTRL_PUNCT},
        {L"Convert", FC_OPT_CONVERT},
        {L"ConvertKinds", FC_OPT_CONVERT_KINDS},
        {L"ConvertRocFirst", FC_OPT_CONVERT_ROC_FIRST},
    };
    for (const auto& o : kOptions) {
        DWORD v = 0, size = sizeof(v);
        if (RegGetValueW(HKEY_CURRENT_USER, key.c_str(), o.name, RRF_RT_REG_DWORD, nullptr, &v,
                         &size) == ERROR_SUCCESS)
            fc_engine_set_option(e, o.option, v);
    }
}

}  // namespace

int32_t LocalUtcOffsetMinutes() noexcept {
    TIME_ZONE_INFORMATION tz{};
    const DWORD r = GetTimeZoneInformation(&tz);
    LONG bias = tz.Bias;
    if (r == TIME_ZONE_ID_DAYLIGHT) bias += tz.DaylightBias;
    else if (r == TIME_ZONE_ID_STANDARD) bias += tz.StandardBias;
    else if (r == TIME_ZONE_ID_INVALID) return 480;
    return static_cast<int32_t>(-bias);
}

DWORD ReadUserOption(const wchar_t* name, DWORD def) noexcept {
    try {
        DWORD v = 0, size = sizeof(v);
        if (RegGetValueW(HKEY_CURRENT_USER, OptionsKey().c_str(), name, RRF_RT_REG_DWORD, nullptr, &v, &size) ==
            ERROR_SUCCESS)
            return v;
    } catch (...) {
    }
    return def;
}

namespace {

BOOL CALLBACK InitDict(PINIT_ONCE, PVOID, PVOID*) {
    if (fc_abi_version() != FC_ABI_VERSION) {
        Log(L"fangcang-core ABI 版本不符");
        return TRUE;
    }
    std::wstring dir = ModuleDirectory();
    if (!dir.empty()) g_dict = LoadDictFromFile(dir + kSystemDictRelPath);
    return TRUE;
}

// 呼叫「回傳長度、寫入緩衝區」形式的函式，取回整個字串。
template <class Fn>
std::wstring ReadUtf16(Fn fn) {
    size_t n = fn(nullptr, 0);
    std::wstring s(n, L'\0');
    if (n) {
        size_t m = fn(reinterpret_cast<uint16_t*>(s.data()), n);
        s.resize(m < n ? m : n);
    }
    return s;
}

// ---- 字型檢查：符號表不列系統字型畫不出來的符號 ----

// MapCharacters 需要的文字來源：只有一段文字、沒有地區與數字替換。
class SingleRunSource final : public IDWriteTextAnalysisSource {
public:
    SingleRunSource(const wchar_t* text, UINT32 len) : text_(text), len_(len) {}
    STDMETHODIMP QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_INVALIDARG;
        if (riid == __uuidof(IUnknown) || riid == __uuidof(IDWriteTextAnalysisSource)) {
            *ppv = static_cast<IDWriteTextAnalysisSource*>(this);
            return S_OK;
        }
        *ppv = nullptr;
        return E_NOINTERFACE;
    }
    // 只在堆疊上使用，不靠參考計數釋放。
    STDMETHODIMP_(ULONG) AddRef() override { return 1; }
    STDMETHODIMP_(ULONG) Release() override { return 1; }
    STDMETHODIMP GetTextAtPosition(UINT32 pos, const WCHAR** text, UINT32* len) override {
        *text = pos < len_ ? text_ + pos : nullptr;
        *len = pos < len_ ? len_ - pos : 0;
        return S_OK;
    }
    STDMETHODIMP GetTextBeforePosition(UINT32 pos, const WCHAR** text, UINT32* len) override {
        *text = pos > 0 && pos <= len_ ? text_ : nullptr;
        *len = pos > 0 && pos <= len_ ? pos : 0;
        return S_OK;
    }
    DWRITE_READING_DIRECTION STDMETHODCALLTYPE GetParagraphReadingDirection() override {
        return DWRITE_READING_DIRECTION_LEFT_TO_RIGHT;
    }
    STDMETHODIMP GetLocaleName(UINT32 pos, UINT32* len, const WCHAR** locale) override {
        *len = pos < len_ ? len_ - pos : 0;
        *locale = L"zh-TW";
        return S_OK;
    }
    STDMETHODIMP GetNumberSubstitution(UINT32 pos, UINT32* len, IDWriteNumberSubstitution** sub) override {
        *len = pos < len_ ? len_ - pos : 0;
        *sub = nullptr;
        return S_OK;
    }

private:
    const wchar_t* text_;
    UINT32 len_;
};

// 不佔字形的控制字元（ZWJ、異體字選擇符、標籤字元等）：字型沒有也不影響顯示。
bool IsIgnorable(UINT32 cp) {
    return cp == 0x200D || cp == 0x200C || cp == 0x20E3 || (cp >= 0xFE00 && cp <= 0xFE0F) ||
           (cp >= 0xE0020 && cp <= 0xE007F) || (cp >= 0xE0100 && cp <= 0xE01EF);
}

struct FontFallback {
    Microsoft::WRL::ComPtr<IDWriteFontFallback> fallback;
    Microsoft::WRL::ComPtr<IDWriteFontCollection> fonts;
};

INIT_ONCE g_fallbackOnce = INIT_ONCE_STATIC_INIT;
FontFallback* g_fallback = nullptr;

BOOL CALLBACK InitFallback(PINIT_ONCE, PVOID, PVOID*) {
    Microsoft::WRL::ComPtr<IDWriteFactory2> factory;
    if (FAILED(DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory2),
                                   reinterpret_cast<IUnknown**>(factory.GetAddressOf()))))
        return TRUE;
    auto* f = new (std::nothrow) FontFallback;
    if (!f) return TRUE;
    if (FAILED(factory->GetSystemFontFallback(&f->fallback)) ||
        FAILED(factory->GetSystemFontCollection(&f->fonts, FALSE))) {
        delete f;
        return TRUE;
    }
    g_fallback = f;
    return TRUE;
}

// 候選視窗的字型（含系統後援字型）畫得出這段文字的每個字元時回傳 1。
int32_t RenderCheck(void*, const uint16_t* text, size_t len) noexcept {
    InitOnceExecuteOnce(&g_fallbackOnce, InitFallback, nullptr, nullptr);
    if (!g_fallback || len == 0) return 1;  // 無法判斷時全部列出
    try {
        const auto* s = reinterpret_cast<const wchar_t*>(text);
        const UINT32 n = static_cast<UINT32>(len);
        SingleRunSource source(s, n);
        UINT32 pos = 0;
        while (pos < n) {
            UINT32 mapped = 0;
            float scale = 1.0f;
            Microsoft::WRL::ComPtr<IDWriteFont> font;
            if (FAILED(g_fallback->fallback->MapCharacters(&source, pos, n - pos, g_fallback->fonts.Get(),
                                                           kCandidateFontFamily, DWRITE_FONT_WEIGHT_NORMAL,
                                                           DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL,
                                                           &mapped, &font, &scale)))
                return 1;
            if (mapped == 0) return 0;
            for (UINT32 i = pos; i < pos + mapped; ++i) {
                UINT32 cp = s[i];
                if (IS_HIGH_SURROGATE(s[i]) && i + 1 < pos + mapped && IS_LOW_SURROGATE(s[i + 1])) {
                    cp = 0x10000 + ((cp - 0xD800) << 10) + (s[i + 1] - 0xDC00);
                    ++i;
                }
                if (IsIgnorable(cp)) continue;
                BOOL has = FALSE;
                if (!font || FAILED(font->HasCharacter(cp, &has)) || !has) return 0;
            }
            pos += mapped;
        }
        return 1;
    } catch (...) {
        return 1;
    }
}

}  // namespace

std::unique_ptr<CoreEngine> CoreEngine::Create() noexcept {
    InitOnceExecuteOnce(&g_dictOnce, InitDict, nullptr, nullptr);
    if (!g_dict) return nullptr;
    FcEngine* e = fc_engine_new(g_dict);
    if (!e) return nullptr;
    std::unique_ptr<CoreEngine> p(new (std::nothrow) CoreEngine(e));
    if (!p) {
        fc_engine_free(e);
        return nullptr;
    }
    fc_engine_set_render_check(e, RenderCheck, nullptr);
    p->SyncUserData();
    return p;
}

void CoreEngine::SyncUserData() noexcept {
    ApplyUserOptions(engine_);
    SyncUserDict(engine_, &userGeneration_);
}

void CoreEngine::SetPrivate(bool privateField) noexcept { fc_engine_set_private(engine_, privateField ? 1 : 0); }

void CoreEngine::SaveJournal() noexcept {
    size_t n = fc_engine_take_journal(engine_, nullptr, 0);
    if (n == 0) return;
    try {
        std::string s(n, '\0');
        if (fc_engine_take_journal(engine_, reinterpret_cast<uint8_t*>(s.data()), n) == n) AppendJournal(s);
    } catch (...) {
    }
}

CoreEngine::~CoreEngine() { fc_engine_free(engine_); }

bool CoreEngine::TestKey(const FcKey& key) const noexcept {
    return fc_engine_test_key(engine_, &key) != 0;
}

bool CoreEngine::ProcessKey(const FcKey& key) noexcept {
    // 格式轉換的「今天」「現在」用本地時間：每次按鍵前更新時區差（夏令時間也跟著變）。
    fc_engine_set_utc_offset(engine_, LocalUtcOffsetMinutes());
    return fc_engine_process_key(engine_, &key) != 0;
}

bool CoreEngine::IsComposing() const noexcept { return fc_engine_is_composing(engine_) != 0; }

void CoreEngine::Reset() noexcept { fc_engine_reset(engine_); }

void CoreEngine::Flush() noexcept { fc_engine_flush(engine_); }

bool CoreEngine::IsAssociation() const noexcept { return fc_engine_is_association(engine_) != 0; }

bool CoreEngine::CommaPending() const noexcept { return fc_engine_comma_pending(engine_) != 0; }

bool CoreEngine::Tick() noexcept { return fc_engine_tick(engine_) != 0; }

uint32_t CoreEngine::TakeModeEvent() noexcept { return fc_engine_take_mode_event(engine_); }

bool CoreEngine::ConvertEnabled() const noexcept { return fc_engine_get_option(engine_, FC_OPT_CONVERT) != 0; }

uint32_t CoreEngine::SpecialMode() const noexcept { return fc_engine_special_mode(engine_); }

bool CoreEngine::ToggleSpecial(uint32_t mode) noexcept {
    fc_engine_set_utc_offset(engine_, LocalUtcOffsetMinutes());
    return fc_engine_toggle_special(engine_, mode) != 0;
}

bool CoreEngine::IdiomEnabled() const noexcept { return fc_engine_get_option(engine_, FC_OPT_IDIOM) != 0; }

bool CoreEngine::SimplifiedEnabled() const noexcept {
    return fc_engine_get_option(engine_, FC_OPT_SIMPLIFIED) != 0;
}

void CoreEngine::SetSimplified(bool on) noexcept {
    fc_engine_set_option(engine_, FC_OPT_SIMPLIFIED, on ? 1 : 0);
    // 存回使用者選項，換程式、重開機都維持；方倉助手的設定頁讀同一個值。
    const DWORD v = on ? 1 : 0;
    const LSTATUS st =
        RegSetKeyValueW(HKEY_CURRENT_USER, OptionsKey().c_str(), L"Simplified", REG_DWORD, &v, sizeof(v));
    if (st != ERROR_SUCCESS) LogF(L"儲存打繁出簡設定失敗：%ld", static_cast<long>(st));
}

PreeditState CoreEngine::PreeditDetail() const {
    PreeditState p;
    p.text = Preedit();
    p.caret = fc_engine_preedit_caret(engine_);
    size_t n = fc_engine_preedit_attrs(engine_, nullptr, 0);
    p.attrs.resize(n);
    if (n) n = fc_engine_preedit_attrs(engine_, p.attrs.data(), n);
    p.attrs.resize(n < p.attrs.size() ? n : p.attrs.size());
    if (p.caret > p.text.size()) p.caret = p.text.size();
    return p;
}

uint32_t CoreEngine::Mode() const noexcept { return fc_engine_get_mode(engine_); }

void CoreEngine::SetMode(uint32_t mode) noexcept { fc_engine_set_mode(engine_, mode); }

std::wstring CoreEngine::Preedit() const {
    return ReadUtf16([&](uint16_t* b, size_t c) { return fc_engine_preedit(engine_, b, c); });
}

std::wstring CoreEngine::ChosenText() const {
    return ReadUtf16([&](uint16_t* b, size_t c) { return fc_engine_chosen_text(engine_, b, c); });
}

int CoreEngine::AddWord(const std::wstring& text) noexcept {
    return fc_engine_add_word(engine_, reinterpret_cast<const uint16_t*>(text.data()), text.size());
}

std::wstring CoreEngine::TakeCommit() {
    std::wstring s = ReadUtf16([&](uint16_t* b, size_t c) { return fc_engine_commit(engine_, b, c); });
    fc_engine_clear_commit(engine_);
    return s;
}

CandidateSnapshot CoreEngine::Candidates() const {
    CandidateSnapshot snap;
    FcPageInfo info{};
    fc_engine_page_info(engine_, &info);
    if (info.total == 0) {
        snap.title = ReadUtf16([&](uint16_t* b, size_t c) { return fc_engine_mode_header(engine_, b, c); });
        if (!snap.title.empty())
            snap.highlightComment =
                ReadUtf16([&](uint16_t* b, size_t c) { return fc_engine_mode_hint(engine_, b, c); });
        return snap;
    }
    snap.items.reserve(info.total);
    for (uint32_t i = 0; i < info.total; ++i) {
        snap.items.push_back(
            ReadUtf16([&](uint16_t* b, size_t c) { return fc_engine_candidate(engine_, i, b, c); }));
    }
    snap.highlight = info.highlight;
    snap.pageStart = info.page_start;
    snap.pageLen = info.page_len;
    snap.pageSize = info.page_size ? info.page_size : 9;
    snap.highlightComment = ReadUtf16(
        [&](uint16_t* b, size_t c) { return fc_engine_candidate_comment(engine_, info.highlight, b, c); });
    snap.title = ReadUtf16([&](uint16_t* b, size_t c) { return fc_engine_mode_header(engine_, b, c); });
    const int32_t tab = fc_engine_symbol_tab(engine_);
    if (tab >= 0) {
        const std::wstring header =
            ReadUtf16([&](uint16_t* b, size_t c) { return fc_engine_symbol_header(engine_, b, c); });
        size_t start = 0;
        while (true) {
            const size_t tabPos = header.find(L'\t', start);
            snap.symbolTabs.push_back(header.substr(start, tabPos - start));
            if (tabPos == std::wstring::npos) break;
            start = tabPos + 1;
        }
        snap.symbolTab = static_cast<UINT>(tab) < snap.symbolTabs.size() ? static_cast<UINT>(tab) : 0;
    }
    return snap;
}

bool CoreEngine::InSymbols() const noexcept { return fc_engine_symbol_tab(engine_) >= 0; }

bool CoreEngine::InsertSymbol(const std::wstring& text) noexcept {
    return fc_engine_insert_symbol(engine_, reinterpret_cast<const uint16_t*>(text.data()), text.size()) != 0;
}

bool CoreEngine::SelectCandidate(size_t index) noexcept {
    return fc_engine_select_candidate(engine_, index) != 0;
}

bool CoreEngine::SetHighlight(size_t index) noexcept {
    return fc_engine_set_highlight(engine_, index) != 0;
}

void CoreEngine::ReleaseSharedDict() noexcept {
    // 引擎持有詞庫的參考；這裡只在所有文字服務都釋放後（DLL 卸載）才會被呼叫。
    if (g_dict) {
        fc_dict_release(g_dict);
        g_dict = nullptr;
    }
    if (g_dictView) {
        UnmapViewOfFile(g_dictView);
        g_dictView = nullptr;
    }
    if (g_dictMapping) {
        CloseHandle(g_dictMapping);
        g_dictMapping = nullptr;
    }
    ReleaseUserStore();
}

namespace {

// 美式鍵盤：OEM 鍵與數字列的（不按 Shift, 按 Shift）字元。
bool OemChar(WPARAM vk, bool shift, char* out) {
    static const struct {
        WPARAM vk;
        char plain, shifted;
    } kOem[] = {
        {VK_OEM_1, ';', ':'},      {VK_OEM_PLUS, '=', '+'},  {VK_OEM_COMMA, ',', '<'},
        {VK_OEM_MINUS, '-', '_'},  {VK_OEM_PERIOD, '.', '>'}, {VK_OEM_2, '/', '?'},
        {VK_OEM_3, '`', '~'},      {VK_OEM_4, '[', '{'},     {VK_OEM_5, '\\', '|'},
        {VK_OEM_6, ']', '}'},      {VK_OEM_7, '\'', '"'},
    };
    for (const auto& k : kOem) {
        if (k.vk == vk) {
            *out = shift ? k.shifted : k.plain;
            return true;
        }
    }
    if (vk >= '0' && vk <= '9') {
        static const char kShiftedDigits[] = ")!@#$%^&*(";
        *out = shift ? kShiftedDigits[vk - '0'] : static_cast<char>(vk);
        return true;
    }
    if (vk >= VK_NUMPAD0 && vk <= VK_NUMPAD9) {
        *out = static_cast<char>('0' + (vk - VK_NUMPAD0));
        return true;
    }
    switch (vk) {
    case VK_MULTIPLY: *out = '*'; return true;
    case VK_ADD: *out = '+'; return true;
    case VK_SUBTRACT: *out = '-'; return true;
    case VK_DECIMAL: *out = '.'; return true;
    case VK_DIVIDE: *out = '/'; return true;
    default: return false;
    }
}

}  // namespace

bool TranslateVirtualKey(WPARAM vk, FcKey* out) noexcept {
    const bool shift = (GetKeyState(VK_SHIFT) & 0x8000) != 0;
    const bool caps = (GetKeyState(VK_CAPITAL) & 0x0001) != 0;
    const bool ctrl = (GetKeyState(VK_CONTROL) & 0x8000) != 0;
    const bool alt = (GetKeyState(VK_MENU) & 0x8000) != 0;

    FcKey k{};
    k.modifiers = (shift ? FC_MOD_SHIFT : 0) | (ctrl ? FC_MOD_CTRL : 0) | (alt ? FC_MOD_ALT : 0);

    char ch = 0;
    if (vk >= 'A' && vk <= 'Z') {
        k.kind = FC_KEY_CHAR;
        // Shift 與 Caps Lock 擇一時為大寫：大寫字母在中文模式不組字，等於臨時打英文。
        k.ch = static_cast<uint32_t>(((shift != caps) ? 'A' : 'a') + (vk - 'A'));
    } else if (OemChar(vk, shift, &ch)) {
        k.kind = FC_KEY_CHAR;
        k.ch = static_cast<uint32_t>(ch);
    } else {
        switch (vk) {
        case VK_SPACE: k.kind = FC_KEY_SPACE; break;
        case VK_TAB: k.kind = FC_KEY_TAB; break;
        case VK_BACK: k.kind = FC_KEY_BACKSPACE; break;
        case VK_ESCAPE: k.kind = FC_KEY_ESCAPE; break;
        case VK_RETURN: k.kind = FC_KEY_ENTER; break;
        case VK_UP: k.kind = FC_KEY_UP; break;
        case VK_DOWN: k.kind = FC_KEY_DOWN; break;
        case VK_LEFT: k.kind = FC_KEY_LEFT; break;
        case VK_RIGHT: k.kind = FC_KEY_RIGHT; break;
        case VK_PRIOR: k.kind = FC_KEY_PAGEUP; break;
        case VK_NEXT: k.kind = FC_KEY_PAGEDOWN; break;
        case VK_HOME: k.kind = FC_KEY_HOME; break;
        case VK_END: k.kind = FC_KEY_END; break;
        case VK_DELETE: k.kind = FC_KEY_DELETE; break;
        // 修飾鍵與系統鍵本身永遠不攔。
        case VK_SHIFT: case VK_LSHIFT: case VK_RSHIFT:
        case VK_CONTROL: case VK_LCONTROL: case VK_RCONTROL:
        case VK_MENU: case VK_LMENU: case VK_RMENU:
        case VK_LWIN: case VK_RWIN: case VK_APPS:
        case VK_CAPITAL: case VK_NUMLOCK: case VK_SCROLL:
        case VK_PROCESSKEY: case VK_PACKET:
            return false;
        default: k.kind = FC_KEY_OTHER; break;
        }
    }
    *out = k;
    return true;
}

}  // namespace fc
