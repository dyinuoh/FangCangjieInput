// SPDX-License-Identifier: GPL-3.0-or-later
#include "CandidateWindow.h"

#include <dwmapi.h>
#include <shellscalingapi.h>
#include <uiautomation.h>

#include <algorithm>
#include <cmath>
#include <new>

#include "Globals.h"
#include "Log.h"

using Microsoft::WRL::ComPtr;

namespace fc {
namespace {

constexpr wchar_t kClassName[] = L"FangCangCandidateWindow";
ATOM g_classAtom = 0;

// 版面（DIP，依 DPI 縮放）。
constexpr float kPadding = 6.0f;
constexpr float kItemGap = 2.0f;
constexpr float kItemPadH = 8.0f;
constexpr float kItemPadV = 4.0f;
constexpr float kLabelGap = 5.0f;
constexpr float kCornerRadius = 4.0f;
constexpr float kTextSize = 20.0f;
constexpr float kLabelSize = 12.0f;
constexpr float kFooterSize = 12.0f;
constexpr float kFooterGap = 4.0f;
constexpr float kMinWidth = 96.0f;
constexpr float kOffsetFromText = 3.0f;
constexpr UINT_PTR kNoticeTimer = 1;
constexpr UINT kNoticeMs = 2500;

D2D1_COLOR_F Rgb(BYTE r, BYTE g, BYTE b) { return D2D1::ColorF(r / 255.0f, g / 255.0f, b / 255.0f); }
D2D1_COLOR_F FromColorRef(COLORREF c) { return Rgb(GetRValue(c), GetGValue(c), GetBValue(c)); }

bool ReadDword(HKEY root, const wchar_t* path, const wchar_t* name, DWORD* out) {
    DWORD size = sizeof(DWORD);
    return RegGetValueW(root, path, name, RRF_RT_REG_DWORD, nullptr, out, &size) == ERROR_SUCCESS;
}

// 本範圍內把執行緒切到 per-monitor v2，候選視窗以實體像素處理位置與大小。
class DpiScope {
public:
    DpiScope() : old_(SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)) {}
    ~DpiScope() {
        if (old_) SetThreadDpiAwarenessContext(old_);
    }

private:
    DPI_AWARENESS_CONTEXT old_;
};

}  // namespace

// ---- UIA provider ----

class CandidateUia final : public IRawElementProviderSimple {
public:
    explicit CandidateUia(CandidateWindow* owner) : owner_(owner) { DllAddRef(); }

    void Detach() { owner_ = nullptr; }

    STDMETHODIMP QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_INVALIDARG;
        *ppv = nullptr;
        if (riid == IID_IUnknown || riid == __uuidof(IRawElementProviderSimple)) {
            *ppv = static_cast<IRawElementProviderSimple*>(this);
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

    STDMETHODIMP get_ProviderOptions(ProviderOptions* ret) override {
        if (!ret) return E_INVALIDARG;
        *ret = static_cast<ProviderOptions>(ProviderOptions_ServerSideProvider |
                                            ProviderOptions_UseComThreading);
        return S_OK;
    }
    STDMETHODIMP GetPatternProvider(PATTERNID, IUnknown** ret) override {
        if (!ret) return E_INVALIDARG;
        *ret = nullptr;
        return S_OK;
    }
    STDMETHODIMP GetPropertyValue(PROPERTYID id, VARIANT* ret) override {
        if (!ret) return E_INVALIDARG;
        VariantInit(ret);
        if (!owner_) return UIA_E_ELEMENTNOTAVAILABLE;
        switch (id) {
        case UIA_AutomationIdPropertyId:
            ret->vt = VT_BSTR;
            ret->bstrVal = SysAllocString(L"IME_Candidate_Window");
            break;
        case UIA_NamePropertyId:
            ret->vt = VT_BSTR;
            ret->bstrVal = SysAllocString(owner_->AccessibleName().c_str());
            break;
        case UIA_ClassNamePropertyId:
            ret->vt = VT_BSTR;
            ret->bstrVal = SysAllocString(kClassName);
            break;
        case UIA_ControlTypePropertyId:
            ret->vt = VT_I4;
            ret->lVal = UIA_ListControlTypeId;
            break;
        case UIA_IsKeyboardFocusablePropertyId:
            ret->vt = VT_BOOL;
            ret->boolVal = VARIANT_FALSE;
            break;
        default:
            break;
        }
        return S_OK;
    }
    STDMETHODIMP get_HostRawElementProvider(IRawElementProviderSimple** ret) override {
        if (!ret) return E_INVALIDARG;
        *ret = nullptr;
        if (!owner_ || !owner_->hwnd()) return UIA_E_ELEMENTNOTAVAILABLE;
        return UiaHostProviderFromHwnd(owner_->hwnd(), ret);
    }

private:
    ~CandidateUia() { DllRelease(); }
    LONG ref_ = 1;
    CandidateWindow* owner_;
};

// ---- CandidateWindow ----

CandidateWindow::CandidateWindow() {}

CandidateWindow::~CandidateWindow() {
    if (hwnd_) DestroyWindow(hwnd_);
    if (uia_) {
        uia_->Detach();
        UiaDisconnectProvider(uia_);
        uia_->Release();
        uia_ = nullptr;
    }
}

void CandidateWindow::UnregisterClass() {
    if (g_classAtom) {
        ::UnregisterClassW(kClassName, g_hInst);
        g_classAtom = 0;
    }
}

bool CandidateWindow::EnsureWindow(HWND owner) {
    if (hwnd_) {
        // owner 換了（焦點到別的視窗）就跟著換，讓候選視窗隨應用程式最小化等。
        if (owner && GetWindow(hwnd_, GW_OWNER) != owner)
            SetWindowLongPtrW(hwnd_, GWLP_HWNDPARENT, reinterpret_cast<LONG_PTR>(owner));
        return true;
    }
    if (!g_classAtom) {
        WNDCLASSEXW wc{sizeof(wc)};
        wc.style = CS_DROPSHADOW | CS_HREDRAW | CS_VREDRAW;
        wc.lpfnWndProc = WndProc;
        wc.hInstance = g_hInst;
        wc.hCursor = LoadCursorW(nullptr, IDC_ARROW);
        wc.lpszClassName = kClassName;
        g_classAtom = RegisterClassExW(&wc);
        if (!g_classAtom && GetLastError() != ERROR_CLASS_ALREADY_EXISTS) {
            LogF(L"註冊候選視窗類別失敗（錯誤 %lu）", GetLastError());
            return false;
        }
        if (!g_classAtom) g_classAtom = 1;  // 已存在（例如上次卸載未清掉）
    }
    DpiScope dpi;
    hwnd_ = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST, kClassName, L"",
                            WS_POPUP, 0, 0, 1, 1, owner, nullptr, g_hInst, this);
    if (!hwnd_) {
        LogF(L"建立候選視窗失敗（錯誤 %lu）", GetLastError());
        return false;
    }
    DWM_WINDOW_CORNER_PREFERENCE corner = DWMWCP_ROUNDSMALL;
    DwmSetWindowAttribute(hwnd_, DWMWA_WINDOW_CORNER_PREFERENCE, &corner, sizeof(corner));
    uia_ = new (std::nothrow) CandidateUia(this);
    LoadTheme();
    return true;
}

void CandidateWindow::LoadTheme() {
    // 設定 > 協助工具 > 文字大小（100%～225%）。
    DWORD textScale = 100;
    ReadDword(HKEY_CURRENT_USER, L"Software\\Microsoft\\Accessibility", L"TextScaleFactor", &textScale);
    textScale_ = std::clamp(static_cast<float>(textScale), 100.0f, 225.0f) / 100.0f;

    HIGHCONTRASTW hc{sizeof(hc)};
    if (SystemParametersInfoW(SPI_GETHIGHCONTRAST, sizeof(hc), &hc, 0) && (hc.dwFlags & HCF_HIGHCONTRASTON)) {
        theme_.highContrast = true;
        theme_.background = FromColorRef(GetSysColor(COLOR_WINDOW));
        theme_.text = FromColorRef(GetSysColor(COLOR_WINDOWTEXT));
        theme_.secondaryText = theme_.text;
        theme_.highlight = FromColorRef(GetSysColor(COLOR_HIGHLIGHT));
        theme_.highlightText = FromColorRef(GetSysColor(COLOR_HIGHLIGHTTEXT));
        theme_.border = theme_.text;
    } else {
        theme_.highContrast = false;
        DWORD light = 1;
        ReadDword(HKEY_CURRENT_USER, L"Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
                  L"AppsUseLightTheme", &light);
        if (light) {
            theme_.background = Rgb(0xF9, 0xF9, 0xF9);
            theme_.text = Rgb(0x1A, 0x1A, 0x1A);
            theme_.secondaryText = Rgb(0x5F, 0x5F, 0x5F);
            theme_.border = Rgb(0xE0, 0xE0, 0xE0);
        } else {
            theme_.background = Rgb(0x2B, 0x2B, 0x2B);
            theme_.text = Rgb(0xFF, 0xFF, 0xFF);
            theme_.secondaryText = Rgb(0xC5, 0xC5, 0xC5);
            theme_.border = Rgb(0x40, 0x40, 0x40);
        }
        // 強調色存成 0xAABBGGRR；讀不到時用 Windows 預設藍。
        DWORD accent = 0;
        BYTE r = 0x00, g = 0x67, b = 0xC0;
        if (ReadDword(HKEY_CURRENT_USER, L"Software\\Microsoft\\Windows\\DWM", L"AccentColor", &accent)) {
            r = static_cast<BYTE>(accent & 0xFF);
            g = static_cast<BYTE>((accent >> 8) & 0xFF);
            b = static_cast<BYTE>((accent >> 16) & 0xFF);
        }
        theme_.highlight = Rgb(r, g, b);
        const float lum = 0.2126f * r + 0.7152f * g + 0.0722f * b;
        theme_.highlightText = lum > 150.0f ? Rgb(0, 0, 0) : Rgb(0xFF, 0xFF, 0xFF);
    }
    if (hwnd_) {
        COLORREF border = RGB(static_cast<BYTE>(theme_.border.r * 255), static_cast<BYTE>(theme_.border.g * 255),
                              static_cast<BYTE>(theme_.border.b * 255));
        DwmSetWindowAttribute(hwnd_, DWMWA_BORDER_COLOR, &border, sizeof(border));
    }
}

bool CandidateWindow::EnsureDeviceResources() {
    if (!d2d_ && FAILED(D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, d2d_.GetAddressOf())))
        return false;
    if (!dwrite_ && FAILED(DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory),
                                               reinterpret_cast<IUnknown**>(dwrite_.GetAddressOf()))))
        return false;
    if (formatScale_ != scale_ * textScale_) {
        textFormat_.Reset();
        labelFormat_.Reset();
        footerFormat_.Reset();
        auto make = [&](const wchar_t* family, float size, IDWriteTextFormat** out) {
            return dwrite_->CreateTextFormat(family, nullptr, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL,
                                             DWRITE_FONT_STRETCH_NORMAL, size * scale_ * textScale_, L"zh-TW", out);
        };
        if (FAILED(make(kCandidateFontFamily, kTextSize, &textFormat_)) ||
            FAILED(make(L"Segoe UI", kLabelSize, &labelFormat_)) ||
            FAILED(make(kCandidateFontFamily, kFooterSize, &footerFormat_)))
            return false;
        for (auto* f : {textFormat_.Get(), labelFormat_.Get(), footerFormat_.Get()})
            f->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        formatScale_ = scale_ * textScale_;
    }
    if (!target_ && hwnd_) {
        // 以 96 DPI 建立：1 DIP = 1 像素，縮放由版面自己乘 scale_。
        D2D1_RENDER_TARGET_PROPERTIES props = D2D1::RenderTargetProperties(
            D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1::PixelFormat(), 96.0f, 96.0f);
        D2D1_HWND_RENDER_TARGET_PROPERTIES hprops = D2D1::HwndRenderTargetProperties(
            hwnd_, D2D1::SizeU(static_cast<UINT32>(std::max<LONG>(size_.cx, 1)),
                               static_cast<UINT32>(std::max<LONG>(size_.cy, 1))));
        if (FAILED(d2d_->CreateHwndRenderTarget(props, hprops, &target_))) return false;
        target_->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        if (FAILED(target_->CreateSolidColorBrush(theme_.text, &brush_))) {
            target_.Reset();
            return false;
        }
    }
    return true;
}

void CandidateWindow::ReleaseDeviceResources() {
    brush_.Reset();
    target_.Reset();
}

void CandidateWindow::Layout() {
    items_.clear();
    header_.clear();
    hasFooter_ = false;
    if (!EnsureDeviceResources()) return;

    auto measure = [&](IDWriteTextFormat* fmt, const std::wstring& s, float* w, float* h) {
        *w = 0;
        *h = fmt->GetFontSize() * 1.3f;
        ComPtr<IDWriteTextLayout> layout;
        if (SUCCEEDED(dwrite_->CreateTextLayout(s.c_str(), static_cast<UINT32>(s.size()), fmt, 10000.0f,
                                                10000.0f, &layout))) {
            DWRITE_TEXT_METRICS m{};
            if (SUCCEEDED(layout->GetMetrics(&m))) {
                *w = m.widthIncludingTrailingWhitespace;
                *h = m.height;
            }
        }
    };

    const float s = scale_;
    float textH = 0, labelH = 0, tmpW = 0;
    measure(textFormat_.Get(), L"我", &tmpW, &textH);
    measure(labelFormat_.Get(), L"9", &tmpW, &labelH);
    const float itemH = std::max(textH, labelH) + 2 * kItemPadV * s;

    if (!snap_.notice.empty()) {
        float nw = 0, nh = 0;
        measure(footerFormat_.Get(), snap_.notice, &nw, &nh);
        noticePos_ = D2D1::Point2F((kPadding + kItemPadH) * s, (kPadding + kItemPadV) * s);
        size_.cx = static_cast<LONG>(std::ceil(noticePos_.x * 2 + nw));
        size_.cy = static_cast<LONG>(std::ceil(noticePos_.y * 2 + nh));
        return;
    }

    // 符號表：候選上方一列分頁名稱（‹ 前一個　目前　下一個 ›），或一個標題。
    // 格式轉換、成語快打模式：模式的標題。
    float headerW = 0;
    float y = kPadding * s;
    if (snap_.isSymbols() || !snap_.title.empty()) {
        const auto& tabs = snap_.symbolTabs;
        const UINT cur = snap_.symbolTab;
        std::vector<std::pair<std::wstring, bool>> parts;
        if (!snap_.isSymbols()) {
            parts.push_back({snap_.title, true});
        } else if (tabs.size() == 1) {
            parts.push_back({tabs[0], true});
        } else {
            const size_t n = tabs.size();
            parts.push_back({L"‹ " + tabs[(cur + n - 1) % n], false});
            parts.push_back({tabs[cur], true});
            parts.push_back({tabs[(cur + 1) % n] + L" ›", false});
        }
        float hx = (kPadding + kItemPadH) * s, hh = 0;
        for (auto& [text, current] : parts) {
            float w = 0, h = 0;
            measure(footerFormat_.Get(), text, &w, &h);
            header_.push_back({text, D2D1::Point2F(hx, y), current});
            hx += w + 16 * s;
            hh = std::max(hh, h);
        }
        headerW = hx - 16 * s + kItemPadH * s + kPadding * s;
        const float lineY = y + hh + kFooterGap * s;
        headerLine_ = D2D1::RectF(kPadding * s, lineY, 0, lineY);
        y = lineY + kFooterGap * s;
    }

    float x = kPadding * s;
    for (UINT i = 0; i < snap_.pageLen; ++i) {
        const UINT index = snap_.pageStart + i;
        if (index >= snap_.items.size()) break;
        const std::wstring label = std::to_wstring(i + 1);
        float lw = 0, lh = 0, tw = 0, th = 0;
        measure(labelFormat_.Get(), label, &lw, &lh);
        measure(textFormat_.Get(), snap_.items[index], &tw, &th);
        Item it{};
        it.index = index;
        it.box = D2D1::RectF(x, y, x + kItemPadH * s + lw + kLabelGap * s + tw + kItemPadH * s, y + itemH);
        it.label = D2D1::Point2F(x + kItemPadH * s, y + (itemH - lh) / 2);
        it.text = D2D1::Point2F(it.label.x + lw + kLabelGap * s, y + (itemH - th) / 2);
        items_.push_back(it);
        x = it.box.right + kItemGap * s;
    }
    float width = std::max({x - kItemGap * s + kPadding * s, kMinWidth * s, headerW});
    // 模式中沒有候選時只有標題與提示，不留候選那一列。
    float height = items_.empty() ? y - kFooterGap * s : y + itemH;
    footerLineVisible_ = !items_.empty();
    headerLine_.right = width - kPadding * s;

    const UINT pages = snap_.pageCount();
    pageText_ = pages > 1 ? std::to_wstring(snap_.pageStart / snap_.pageSize + 1) + L"/" + std::to_wstring(pages)
                          : std::wstring();
    if (!snap_.highlightComment.empty() || !pageText_.empty()) {
        hasFooter_ = true;
        float cw = 0, ch = 0, pw = 0, ph = 0;
        measure(footerFormat_.Get(), snap_.highlightComment, &cw, &ch);
        measure(footerFormat_.Get(), pageText_, &pw, &ph);
        const float lineY = height + kFooterGap * s;
        footerLine_ = D2D1::RectF(kPadding * s, lineY, 0, lineY);
        const float textY = footerLineVisible_ ? lineY + kFooterGap * s : height + kFooterGap * s;
        width = std::max(width, kPadding * s + kItemPadH * s + cw + 16 * s + pw + kItemPadH * s + kPadding * s);
        commentPos_ = D2D1::Point2F(kPadding * s + kItemPadH * s, textY);
        pagePos_ = D2D1::Point2F(width - kPadding * s - kItemPadH * s - pw, textY);
        footerLine_.right = width - kPadding * s;
        height = textY + std::max(ch, ph);
    }
    height += kPadding * s;
    size_.cx = static_cast<LONG>(std::ceil(width));
    size_.cy = static_cast<LONG>(std::ceil(height));
}

void CandidateWindow::Paint() {
    if (!hwnd_ || !EnsureDeviceResources()) return;
    target_->BeginDraw();
    target_->SetTransform(D2D1::Matrix3x2F::Identity());
    target_->Clear(theme_.background);
    const float s = scale_;

    auto drawText = [&](const std::wstring& str, IDWriteTextFormat* fmt, D2D1_POINT_2F at, const D2D1_COLOR_F& c) {
        brush_->SetColor(c);
        target_->DrawText(str.c_str(), static_cast<UINT32>(str.size()), fmt,
                          D2D1::RectF(at.x, at.y, at.x + 10000.0f, at.y + 10000.0f), brush_.Get(),
                          D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
    };

    if (!snap_.notice.empty()) drawText(snap_.notice, footerFormat_.Get(), noticePos_, theme_.text);
    if (!header_.empty()) {
        for (const HeaderPart& h : header_)
            drawText(h.text, footerFormat_.Get(), h.pos, h.current ? theme_.text : theme_.secondaryText);
        brush_->SetColor(theme_.border);
        target_->DrawLine(D2D1::Point2F(headerLine_.left, headerLine_.top),
                          D2D1::Point2F(headerLine_.right, headerLine_.top), brush_.Get(), std::max(1.0f, s));
    }
    for (size_t i = 0; i < items_.size(); ++i) {
        const Item& it = items_[i];
        const bool hl = it.index == snap_.highlight;
        if (hl) {
            brush_->SetColor(theme_.highlight);
            target_->FillRoundedRectangle(D2D1::RoundedRect(it.box, kCornerRadius * s, kCornerRadius * s),
                                          brush_.Get());
        }
        drawText(std::to_wstring(i + 1), labelFormat_.Get(), it.label, hl ? theme_.highlightText : theme_.secondaryText);
        drawText(snap_.items[it.index], textFormat_.Get(), it.text, hl ? theme_.highlightText : theme_.text);
    }
    if (hasFooter_) {
        if (footerLineVisible_) {
            brush_->SetColor(theme_.border);
            target_->DrawLine(D2D1::Point2F(footerLine_.left, footerLine_.top),
                              D2D1::Point2F(footerLine_.right, footerLine_.top), brush_.Get(), std::max(1.0f, s));
        }
        drawText(snap_.highlightComment, footerFormat_.Get(), commentPos_, theme_.secondaryText);
        drawText(pageText_, footerFormat_.Get(), pagePos_, theme_.secondaryText);
    }
    if (target_->EndDraw() == static_cast<HRESULT>(D2DERR_RECREATE_TARGET)) ReleaseDeviceResources();
}

void CandidateWindow::Reposition(const RECT& textRect, HWND owner) {
    DpiScope dpi;
    // 應用程式回報的是它自己的（可能是邏輯）座標，轉成實體像素。
    POINT tl{textRect.left, textRect.top}, br{textRect.right, textRect.bottom};
    if (owner) {
        LogicalToPhysicalPointForPerMonitorDPI(owner, &tl);
        LogicalToPhysicalPointForPerMonitorDPI(owner, &br);
    }
    RECT rc{tl.x, tl.y, br.x, br.y};

    HMONITOR mon = MonitorFromRect(&rc, MONITOR_DEFAULTTONEAREST);
    UINT dpiX = 96, dpiY = 96;
    if (FAILED(GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &dpiX, &dpiY))) dpiX = 96;
    const float newScale = dpiX / 96.0f;
    if (newScale != scale_) {
        scale_ = newScale;
        ReleaseDeviceResources();
    }
    Layout();

    MONITORINFO mi{sizeof(mi)};
    GetMonitorInfoW(mon, &mi);
    const RECT& work = mi.rcWork;
    const LONG gap = static_cast<LONG>(kOffsetFromText * scale_);
    LONG x = rc.left;
    LONG y = rc.bottom + gap;
    if (y + size_.cy > work.bottom) y = rc.top - gap - size_.cy;  // 下方放不下就翻到上方
    x = std::max(work.left, std::min(x, work.right - size_.cx));
    y = std::max(work.top, std::min(y, work.bottom - size_.cy));

    SetWindowPos(hwnd_, HWND_TOPMOST, x, y, size_.cx, size_.cy, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    if (target_) target_->Resize(D2D1::SizeU(static_cast<UINT32>(size_.cx), static_cast<UINT32>(size_.cy)));
    InvalidateRect(hwnd_, nullptr, FALSE);
}

void CandidateWindow::ShowNotice(const std::wstring& text, const RECT& textRect, HWND owner) {
    CandidateSnapshot keep = (IsVisible() && snap_.notice.empty()) ? snap_ : CandidateSnapshot();
    CandidateSnapshot snap;
    snap.notice = text;
    Show(snap, textRect, owner);
    saved_ = std::move(keep);
    if (hwnd_) SetTimer(hwnd_, kNoticeTimer, kNoticeMs, nullptr);
}

void CandidateWindow::DismissNotice() {
    if (!hwnd_ || snap_.notice.empty()) return;
    KillTimer(hwnd_, kNoticeTimer);
    if (!saved_.shouldShow()) {
        Hide();
        return;
    }
    CandidateSnapshot snap = std::move(saved_);
    saved_ = CandidateSnapshot();
    Update(snap);
}

void CandidateWindow::Show(const CandidateSnapshot& snap, const RECT& textRect, HWND owner) {
    if (!EnsureWindow(owner)) return;
    KillTimer(hwnd_, kNoticeTimer);
    saved_ = CandidateSnapshot();
    const bool wasVisible = IsVisible();
    const std::wstring oldName = AccessibleName();
    snap_ = snap;
    Reposition(textRect, owner);
    NotifyChange(wasVisible ? EVENT_OBJECT_IME_CHANGE : EVENT_OBJECT_IME_SHOW);
    if (uia_ && UiaClientsAreListening()) {
        VARIANT o, n;
        o.vt = n.vt = VT_BSTR;
        o.bstrVal = SysAllocString(oldName.c_str());
        n.bstrVal = SysAllocString(AccessibleName().c_str());
        UiaRaiseAutomationPropertyChangedEvent(uia_, UIA_NamePropertyId, o, n);
        VariantClear(&o);
        VariantClear(&n);
    }
}

void CandidateWindow::Update(const CandidateSnapshot& snap) {
    if (!hwnd_ || !IsVisible()) return;
    RECT rc{};
    GetWindowRect(hwnd_, &rc);
    KillTimer(hwnd_, kNoticeTimer);
    saved_ = CandidateSnapshot();
    snap_ = snap;
    {
        DpiScope dpi;
        Layout();
        SetWindowPos(hwnd_, HWND_TOPMOST, 0, 0, size_.cx, size_.cy, SWP_NOACTIVATE | SWP_NOMOVE);
        if (target_) target_->Resize(D2D1::SizeU(static_cast<UINT32>(size_.cx), static_cast<UINT32>(size_.cy)));
    }
    InvalidateRect(hwnd_, nullptr, FALSE);
    NotifyChange(EVENT_OBJECT_IME_CHANGE);
}

void CandidateWindow::Hide() {
    if (hwnd_) KillTimer(hwnd_, kNoticeTimer);
    snap_.notice.clear();
    saved_ = CandidateSnapshot();
    if (hwnd_ && IsVisible()) {
        ShowWindow(hwnd_, SW_HIDE);
        NotifyChange(EVENT_OBJECT_IME_HIDE);
    }
}

bool CandidateWindow::IsVisible() const { return hwnd_ && IsWindowVisible(hwnd_); }

std::wstring CandidateWindow::AccessibleName() const {
    if (!snap_.notice.empty()) return snap_.notice;
    if (snap_.empty() && !snap_.title.empty())
        return snap_.highlightComment.empty() ? snap_.title : snap_.title + L"，" + snap_.highlightComment;
    if (snap_.empty() || snap_.highlight >= snap_.items.size()) return L"候選字";
    std::wstring name = snap_.items[snap_.highlight];
    name += L"，第 " + std::to_wstring(snap_.highlight + 1) + L" 個，共 " +
            std::to_wstring(snap_.items.size()) + L" 個";
    if (snap_.isSymbols()) {
        // 符號表：符號名稱，以及目前的分頁（或標題）。
        if (!snap_.highlightComment.empty()) name += L"，" + snap_.highlightComment;
        name += L"，" + snap_.symbolTabs[snap_.symbolTab];
    } else if (!snap_.title.empty()) {
        // 模式中：類別（「日期」）或「成語」。
        if (!snap_.highlightComment.empty()) name += L"，" + snap_.highlightComment;
    } else if (!snap_.highlightComment.empty()) {
        name += L"，字根 " + snap_.highlightComment;
    }
    return name;
}

void CandidateWindow::NotifyChange(DWORD winEvent) {
    if (hwnd_) NotifyWinEvent(winEvent, hwnd_, OBJID_CLIENT, CHILDID_SELF);
}

int CandidateWindow::HitTest(POINT pt) const {
    for (const Item& it : items_) {
        if (pt.x >= it.box.left && pt.x < it.box.right && pt.y >= it.box.top && pt.y < it.box.bottom)
            return static_cast<int>(it.index);
    }
    return -1;
}

LRESULT CALLBACK CandidateWindow::WndProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_NCCREATE) {
        auto* cs = reinterpret_cast<CREATESTRUCTW*>(lp);
        auto* created = static_cast<CandidateWindow*>(cs->lpCreateParams);
        created->hwnd_ = hwnd;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(created));
    }
    auto* self = reinterpret_cast<CandidateWindow*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    if (!self) return DefWindowProcW(hwnd, msg, wp, lp);
    if (msg == WM_NCDESTROY) {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        self->hwnd_ = nullptr;
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    try {
        return self->HandleMessage(msg, wp, lp);
    } catch (...) {
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
}

LRESULT CandidateWindow::HandleMessage(UINT msg, WPARAM wp, LPARAM lp) {
    switch (msg) {
    case WM_MOUSEACTIVATE:
        return MA_NOACTIVATE;
    case WM_ERASEBKGND:
        return 1;
    case WM_PAINT: {
        PAINTSTRUCT ps;
        BeginPaint(hwnd_, &ps);
        Paint();
        EndPaint(hwnd_, &ps);
        return 0;
    }
    case WM_TIMER:
        if (wp == kNoticeTimer) {
            DismissNotice();
            return 0;
        }
        break;
    case WM_LBUTTONUP: {
        POINT pt{static_cast<short>(LOWORD(lp)), static_cast<short>(HIWORD(lp))};
        int index = HitTest(pt);
        if (index >= 0 && onSelect) onSelect(static_cast<UINT>(index));
        return 0;
    }
    case WM_SETTINGCHANGE:
    case WM_THEMECHANGED:
    case WM_SYSCOLORCHANGE:
        LoadTheme();
        InvalidateRect(hwnd_, nullptr, FALSE);
        break;
    case WM_GETOBJECT:
        if (static_cast<long>(lp) == static_cast<long>(UiaRootObjectId) && uia_)
            return UiaReturnRawElementProvider(hwnd_, wp, lp, uia_);
        break;
    case WM_DESTROY:
        UiaReturnRawElementProvider(hwnd_, 0, 0, nullptr);
        ReleaseDeviceResources();
        break;
    }
    return DefWindowProcW(hwnd_, msg, wp, lp);
}

}  // namespace fc
