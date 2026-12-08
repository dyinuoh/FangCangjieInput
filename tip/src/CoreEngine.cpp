// SPDX-License-Identifier: GPL-3.0-or-later
#include "CoreEngine.h"

#include "Globals.h"
#include "Log.h"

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

FcDict* LoadDictFromFile(const std::wstring& file) {
    HANDLE h = CreateFileW(file.c_str(), GENERIC_READ, FILE_SHARE_READ, nullptr, OPEN_EXISTING,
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
                dict = fc_dict_open(static_cast<const uint8_t*>(view),
                                    static_cast<size_t>(size.QuadPart));
                UnmapViewOfFile(view);
            }
            CloseHandle(map);
        }
    }
    CloseHandle(h);
    if (!dict) LogF(L"詞庫 %s 無效或損毀", file.c_str());
    return dict;
}

BOOL CALLBACK InitDict(PINIT_ONCE, PVOID, PVOID*) {
    if (fc_abi_version() != FC_ABI_VERSION) {
        Log(L"fangcang-core ABI 版本不符");
        return TRUE;
    }
    std::wstring dir = ModuleDirectory();
    if (!dir.empty()) g_dict = LoadDictFromFile(dir + kSystemDictRelPath);
    return TRUE;
}

std::wstring ReadUtf16(size_t (*fn)(const FcEngine*, uint16_t*, size_t), const FcEngine* e) {
    size_t n = fn(e, nullptr, 0);
    std::wstring s(n, L'\0');
    if (n) {
        size_t m = fn(e, reinterpret_cast<uint16_t*>(s.data()), n);
        s.resize(m < n ? m : n);
    }
    return s;
}

}  // namespace

std::unique_ptr<CoreEngine> CoreEngine::Create() noexcept {
    InitOnceExecuteOnce(&g_dictOnce, InitDict, nullptr, nullptr);
    if (!g_dict) return nullptr;
    FcEngine* e = fc_engine_new(g_dict);
    if (!e) return nullptr;
    std::unique_ptr<CoreEngine> p(new (std::nothrow) CoreEngine(e));
    if (!p) fc_engine_free(e);
    return p;
}

CoreEngine::~CoreEngine() { fc_engine_free(engine_); }

bool CoreEngine::TestKey(const FcKey& key) const noexcept {
    return fc_engine_test_key(engine_, &key) != 0;
}

bool CoreEngine::ProcessKey(const FcKey& key) noexcept {
    return fc_engine_process_key(engine_, &key) != 0;
}

bool CoreEngine::IsComposing() const noexcept { return fc_engine_is_composing(engine_) != 0; }

void CoreEngine::Reset() noexcept { fc_engine_reset(engine_); }

std::wstring CoreEngine::Preedit() const { return ReadUtf16(fc_engine_preedit, engine_); }

std::wstring CoreEngine::TakeCommit() {
    std::wstring s = ReadUtf16(fc_engine_commit, engine_);
    fc_engine_clear_commit(engine_);
    return s;
}

void CoreEngine::ReleaseSharedDict() noexcept {
    if (g_dict) {
        fc_dict_release(g_dict);
        g_dict = nullptr;
    }
}

bool TranslateVirtualKey(WPARAM vk, FcKey* out) noexcept {
    const bool shift = (GetKeyState(VK_SHIFT) & 0x8000) != 0;
    const bool caps = (GetKeyState(VK_CAPITAL) & 0x0001) != 0;
    const bool ctrl = (GetKeyState(VK_CONTROL) & 0x8000) != 0;
    const bool alt = (GetKeyState(VK_MENU) & 0x8000) != 0;

    FcKey k{};
    k.modifiers = (shift ? FC_MOD_SHIFT : 0) | (ctrl ? FC_MOD_CTRL : 0) | (alt ? FC_MOD_ALT : 0);

    if (vk >= 'A' && vk <= 'Z') {
        k.kind = FC_KEY_LETTER;
        k.letter = static_cast<uint32_t>('a' + (vk - 'A'));
        // M0：Caps Lock 開啟時字母當英文（與按住 Shift 相同）。中英切換在 M1 做。
        if (caps) k.modifiers |= FC_MOD_SHIFT;
    } else {
        switch (vk) {
        case VK_SPACE: k.kind = FC_KEY_SPACE; break;
        case VK_BACK: k.kind = FC_KEY_BACKSPACE; break;
        case VK_ESCAPE: k.kind = FC_KEY_ESCAPE; break;
        case VK_RETURN: k.kind = FC_KEY_ENTER; break;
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
