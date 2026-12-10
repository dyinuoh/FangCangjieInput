// SPDX-License-Identifier: GPL-3.0-or-later
#include "LangBarButton.h"

#include <ctffunc.h>
#include <olectl.h>

#include "../res/resource.h"
#include "Globals.h"
#include "fangcang_core.h"

namespace fc {
namespace {

constexpr DWORD kSinkCookie = 0x46430001;  // 只支援一個 sink，cookie 固定

// 工作列是淺色還是深色（與應用程式的淺深色分開設定）。
bool TaskbarIsLight() {
    DWORD v = 0, size = sizeof(v);
    if (RegGetValueW(HKEY_CURRENT_USER, L"Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
                     L"SystemUsesLightTheme", RRF_RT_REG_DWORD, nullptr, &v, &size) != ERROR_SUCCESS)
        return false;
    return v != 0;
}

}  // namespace

LangBarButton::LangBarButton(std::function<uint32_t()> getMode, std::function<void()> onClick,
                             std::function<std::vector<LangBarMenuItem>()> menuItems,
                             std::function<void(POINT)> onMenu, std::function<void(UINT)> onSelect)
    : getMode_(std::move(getMode)),
      onClick_(std::move(onClick)),
      menuItems_(std::move(menuItems)),
      onMenu_(std::move(onMenu)),
      onSelect_(std::move(onSelect)) {
    DllAddRef();
}

LangBarButton::~LangBarButton() { DllRelease(); }

void LangBarButton::Detach() {
    getMode_ = nullptr;
    onClick_ = nullptr;
    menuItems_ = nullptr;
    onMenu_ = nullptr;
    onSelect_ = nullptr;
    sink_.Reset();
}

bool LangBarButton::Chinese() const { return getMode_ && (getMode_() & FC_MODE_CHINESE); }

bool LangBarButton::Simplified() const { return getMode_ && (getMode_() & kLangBarSimplified); }

void LangBarButton::Refresh() {
    if (sink_) sink_->OnUpdate(TF_LBI_ICON | TF_LBI_TEXT | TF_LBI_TOOLTIP);
}

STDMETHODIMP LangBarButton::QueryInterface(REFIID riid, void** ppv) {
    if (!ppv) return E_INVALIDARG;
    *ppv = nullptr;
    if (riid == IID_IUnknown || riid == IID_ITfLangBarItem || riid == IID_ITfLangBarItemButton) {
        *ppv = static_cast<ITfLangBarItemButton*>(this);
    } else if (riid == IID_ITfSource) {
        *ppv = static_cast<ITfSource*>(this);
    } else {
        return E_NOINTERFACE;
    }
    AddRef();
    return S_OK;
}

STDMETHODIMP_(ULONG) LangBarButton::AddRef() { return InterlockedIncrement(&ref_); }

STDMETHODIMP_(ULONG) LangBarButton::Release() {
    ULONG r = InterlockedDecrement(&ref_);
    if (r == 0) delete this;
    return r;
}

STDMETHODIMP LangBarButton::GetInfo(TF_LANGBARITEMINFO* pInfo) {
    if (!pInfo) return E_INVALIDARG;
    pInfo->clsidService = CLSID_FangCangTextService;
    pInfo->guidItem = GUID_LBI_INPUTMODE;
    // BTN_MENU：工作列的輸入指示器要有這個樣式才會處理右鍵（依版本呼叫 OnClick 右鍵或 InitMenu）。
    pInfo->dwStyle = TF_LBI_STYLE_BTN_BUTTON | TF_LBI_STYLE_BTN_MENU | TF_LBI_STYLE_SHOWNINTRAY;
    pInfo->ulSort = 0;
    wcscpy_s(pInfo->szDescription, L"方倉輸入法：中英切換");
    return S_OK;
}

STDMETHODIMP LangBarButton::GetStatus(DWORD* pdwStatus) {
    if (!pdwStatus) return E_INVALIDARG;
    *pdwStatus = 0;
    return S_OK;
}

STDMETHODIMP LangBarButton::Show(BOOL) { return S_OK; }

STDMETHODIMP LangBarButton::GetTooltipString(BSTR* pbstrToolTip) {
    if (!pbstrToolTip) return E_INVALIDARG;
    const uint32_t mode = getMode_ ? getMode_() : 0;
    const wchar_t* text = (mode & FC_MODE_CHINESE)
                              ? ((mode & FC_MODE_FULLWIDTH) ? L"中文、全形（Shift 切換中英，Shift+空白切換全半形）"
                                                            : L"中文、半形（Shift 切換中英，Shift+空白切換全半形）")
                              : ((mode & FC_MODE_FULLWIDTH) ? L"英文、全形（Shift 切換中英，Shift+空白切換全半形）"
                                                            : L"英文、半形（Shift 切換中英，Shift+空白切換全半形）");
    std::wstring tip = text;
    if ((mode & FC_MODE_CHINESE) && (mode & kLangBarSimplified)) tip = L"打繁出簡（送出簡體字）、" + tip;
    if (mode & kLangBarConvert) tip = L"格式轉換模式（Esc 離開）";
    if (mode & kLangBarIdiom) tip = L"成語快打模式（Esc 離開）";
    *pbstrToolTip = SysAllocString(tip.c_str());
    return *pbstrToolTip ? S_OK : E_OUTOFMEMORY;
}

STDMETHODIMP LangBarButton::OnClick(TfLBIClick click, POINT pt, const RECT*) {
    if (click == TF_LBI_CLK_LEFT && onClick_) {
        onClick_();
    } else if (click == TF_LBI_CLK_RIGHT && onMenu_) {
        // 選單期間 Deactivate 可能清掉 onMenu_：先複製一份再呼叫。
        auto menu = onMenu_;
        menu(pt);
    }
    return S_OK;
}

STDMETHODIMP LangBarButton::InitMenu(ITfMenu* pMenu) {
    if (!pMenu) return E_INVALIDARG;
    if (!menuItems_) return S_OK;
    for (const LangBarMenuItem& item : menuItems_()) {
        if (item.id == 0) {
            pMenu->AddMenuItem(0, TF_LBMENUF_SEPARATOR, nullptr, nullptr, nullptr, 0, nullptr);
            continue;
        }
        // ITfMenu 沒有快捷鍵欄：去掉 Tab 之後的部分。
        std::wstring text = item.text.substr(0, item.text.find(L'\t'));
        DWORD flags = (item.checked ? TF_LBMENUF_CHECKED : 0) | (item.grayed ? TF_LBMENUF_GRAYED : 0);
        pMenu->AddMenuItem(item.id, flags, nullptr, nullptr, text.c_str(), static_cast<ULONG>(text.size()), nullptr);
    }
    return S_OK;
}

STDMETHODIMP LangBarButton::OnMenuSelect(UINT wID) {
    if (onSelect_) {
        auto select = onSelect_;
        select(wID);
    }
    return S_OK;
}

STDMETHODIMP LangBarButton::GetIcon(HICON* phIcon) {
    if (!phIcon) return E_INVALIDARG;
    const bool light = TaskbarIsLight();
    const uint32_t mode = getMode_ ? getMode_() : 0;
    const int id = (mode & kLangBarConvert) ? (light ? IDI_MODE_NUM_LIGHT : IDI_MODE_NUM_DARK)
                   : (mode & kLangBarIdiom) ? (light ? IDI_MODE_IDIOM_LIGHT : IDI_MODE_IDIOM_DARK)
                   : !Chinese()             ? (light ? IDI_MODE_EN_LIGHT : IDI_MODE_EN_DARK)
                   : Simplified()           ? (light ? IDI_MODE_ZHS_LIGHT : IDI_MODE_ZHS_DARK)
                                            : (light ? IDI_MODE_ZH_LIGHT : IDI_MODE_ZH_DARK);
    const int size = GetSystemMetrics(SM_CXSMICON);
    // 呼叫端負責 DestroyIcon，所以不用 LR_SHARED。
    *phIcon = static_cast<HICON>(LoadImageW(g_hInst, MAKEINTRESOURCEW(id), IMAGE_ICON, size, size, 0));
    return *phIcon ? S_OK : E_FAIL;
}

STDMETHODIMP LangBarButton::GetText(BSTR* pbstrText) {
    if (!pbstrText) return E_INVALIDARG;
    const uint32_t mode = getMode_ ? getMode_() : 0;
    *pbstrText = SysAllocString((mode & kLangBarConvert) ? L"數"
                                : (mode & kLangBarIdiom) ? L"成"
                                : Chinese()              ? (Simplified() ? L"简" : L"中")
                                                         : L"英");
    return *pbstrText ? S_OK : E_OUTOFMEMORY;
}

STDMETHODIMP LangBarButton::AdviseSink(REFIID riid, IUnknown* punk, DWORD* pdwCookie) {
    if (!punk || !pdwCookie) return E_INVALIDARG;
    if (riid != IID_ITfLangBarItemSink) return CONNECT_E_CANNOTCONNECT;
    if (sink_) return CONNECT_E_ADVISELIMIT;
    if (FAILED(punk->QueryInterface(IID_PPV_ARGS(&sink_)))) return E_NOINTERFACE;
    *pdwCookie = kSinkCookie;
    return S_OK;
}

STDMETHODIMP LangBarButton::UnadviseSink(DWORD dwCookie) {
    if (dwCookie != kSinkCookie || !sink_) return CONNECT_E_NOCONNECTION;
    sink_.Reset();
    return S_OK;
}

}  // namespace fc
