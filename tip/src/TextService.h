// SPDX-License-Identifier: GPL-3.0-or-later
// 方倉的 TSF 文字服務：接按鍵、維護組字區（顯示字根）、候選清單、中英與全半形模式。
#pragma once

#include <windows.h>
#include <msctf.h>
#include <wrl/client.h>

#include <memory>
#include <string>

#include "CandidateListUI.h"
#include "CoreEngine.h"
#include "LangBarButton.h"
#include "Speech.h"
#include "SymbolPanel.h"

namespace fc {

class LangBarButton;

class TextService final : public ITfTextInputProcessorEx,
                          public ITfThreadMgrEventSink,
                          public ITfKeyEventSink,
                          public ITfCompositionSink,
                          public ITfDisplayAttributeProvider,
                          public ITfCompartmentEventSink,
                          public CandidateListOwner {
public:
    static HRESULT CreateInstance(IUnknown* outer, REFIID riid, void** ppv);

    // IUnknown
    STDMETHODIMP QueryInterface(REFIID riid, void** ppv) override;
    STDMETHODIMP_(ULONG) AddRef() override;
    STDMETHODIMP_(ULONG) Release() override;

    // ITfTextInputProcessor / Ex
    STDMETHODIMP Activate(ITfThreadMgr* ptim, TfClientId tid) override;
    STDMETHODIMP ActivateEx(ITfThreadMgr* ptim, TfClientId tid, DWORD dwFlags) override;
    STDMETHODIMP Deactivate() override;

    // ITfThreadMgrEventSink
    STDMETHODIMP OnInitDocumentMgr(ITfDocumentMgr* pdim) override;
    STDMETHODIMP OnUninitDocumentMgr(ITfDocumentMgr* pdim) override;
    STDMETHODIMP OnSetFocus(ITfDocumentMgr* pdimFocus, ITfDocumentMgr* pdimPrevFocus) override;
    STDMETHODIMP OnPushContext(ITfContext* pic) override;
    STDMETHODIMP OnPopContext(ITfContext* pic) override;

    // ITfKeyEventSink
    STDMETHODIMP OnSetFocus(BOOL fForeground) override;
    STDMETHODIMP OnTestKeyDown(ITfContext* pic, WPARAM wParam, LPARAM lParam, BOOL* pfEaten) override;
    STDMETHODIMP OnTestKeyUp(ITfContext* pic, WPARAM wParam, LPARAM lParam, BOOL* pfEaten) override;
    STDMETHODIMP OnKeyDown(ITfContext* pic, WPARAM wParam, LPARAM lParam, BOOL* pfEaten) override;
    STDMETHODIMP OnKeyUp(ITfContext* pic, WPARAM wParam, LPARAM lParam, BOOL* pfEaten) override;
    STDMETHODIMP OnPreservedKey(ITfContext* pic, REFGUID rguid, BOOL* pfEaten) override;

    // ITfCompositionSink
    STDMETHODIMP OnCompositionTerminated(TfEditCookie ecWrite, ITfComposition* pComposition) override;

    // ITfDisplayAttributeProvider
    STDMETHODIMP EnumDisplayAttributeInfo(IEnumTfDisplayAttributeInfo** ppEnum) override;
    STDMETHODIMP GetDisplayAttributeInfo(REFGUID guid, ITfDisplayAttributeInfo** ppInfo) override;

    // ITfCompartmentEventSink
    STDMETHODIMP OnChange(REFGUID rguid) override;

    // CandidateListOwner
    void OnCandidateSelected(UINT index) override;
    void OnCandidateHighlighted(UINT index) override;
    void OnCandidateAborted() override;

private:
    TextService();
    ~TextService();

    IUnknown* Self() { return static_cast<ITfTextInputProcessorEx*>(this); }

    // 依引擎目前狀態更新文件與候選清單：先送出 commit，再顯示 preedit（空字串表示結束組字）。
    HRESULT UpdateDocument(ITfContext* ctx, bool allowAsync = true);
    // 送出組字區已選好的字、丟掉打到一半的碼並結束組字；用於焦點切換、停用、關閉輸入法。
    void CommitPending(bool allowAsync);
    // 切換中英；ctx 用來送出切換時打到一半的碼。
    void ToggleChinese(ITfContext* ctx);
    void ToggleFullWidth();
    // 工作列輸入指示器的右鍵選單。
    std::vector<LangBarMenuItem> ModeMenuItems();
    void ShowModeMenu(POINT pt);
    HWND FocusedContextWindow() const;
    void RunModeMenuCommand(UINT cmd);
    // 請方倉助手開符號面板（在文字游標附近）；面板送回的符號由 InsertFromPanel 送出。
    void OpenSymbolPanel();
    void InsertFromPanel(const std::wstring& text);
    // 有焦點的文件最上層的 context。
    Microsoft::WRL::ComPtr<ITfContext> FocusedContext() const;
    // 進出格式轉換、成語快打模式之後：換圖示、顯示提示、發音。
    void HandleModeEvent();
    // 右鍵選單：進入或離開模式（FC_SPECIAL_*）。
    void ToggleSpecialMode(uint32_t mode);
    // 打繁出簡：右鍵選單切換。
    void ToggleSimplified();
    // 等第二下逗號的計時器：時間到了送出「，」。
    void StartCommaTimer();
    void StopCommaTimer();
    void OnCommaTimer();
    static void CALLBACK CommaTimerProc(HWND, UINT, UINT_PTR id, DWORD);
    // Ctrl+Alt+=：把組字區已選好的字（沒有時用選取的文字）加成使用者詞，並顯示結果。
    void AddWord(ITfContext* ctx);
    // 文字游標附近的螢幕位置（給候選視窗與提示用）。只能在 edit session 中呼叫。
    bool CaretRect(TfEditCookie ec, ITfContext* ctx, ITfRange* range, RECT* rc, HWND* wnd);
    // 依這次的變化決定要不要唸：組字區中新選的字、候選游標移動。送出的文字在 edit session 裡唸。
    // 回傳送出的文字要當成哪一種發音（沒有組字區、選字即送出時，算「選字」）。
    SpeechKind TrackSpeech(const std::wstring& commit, const CandidateSnapshot& snap);
    void ResetSpeechTracking();
    // 模式改變後更新語言列與 conversion compartment。
    void SyncModeToSystem();
    bool KeyboardOpen() const;
    // 重新讀中英切換鍵的選項。
    void ReloadToggleKey();
    // 單按 Caps Lock 放開時：這一下要當成中英切換（大寫鎖定剛被這一下打開）。
    bool CapsToggleReady() const;
    // 把這一下 Caps Lock 打開的大寫鎖定關回去（補送一次按鍵）。
    void RestoreCapsLock();

    // 以下只能在 edit session 中呼叫。
    HRESULT StartComposition(TfEditCookie ec, ITfContext* ctx);
    // 設定組字區文字；沒有 preedit 時清掉顯示屬性、游標放在尾端。
    HRESULT SetCompositionText(TfEditCookie ec, const std::wstring& text, const PreeditState* preedit);
    void EndComposition(TfEditCookie ec);
    void UpdateCandidateUI(TfEditCookie ec, ITfContext* ctx, const CandidateSnapshot& snap, size_t caret);

    // compartment
    HRESULT GetCompartmentDword(REFGUID guid, DWORD* value) const;
    HRESULT SetCompartmentDword(REFGUID guid, DWORD value);
    HRESULT AdviseCompartment(REFGUID guid, DWORD* cookie);
    void UnadviseCompartment(REFGUID guid, DWORD* cookie);

    LONG ref_ = 1;

    Microsoft::WRL::ComPtr<ITfThreadMgr> threadMgr_;
    TfClientId clientId_ = TF_CLIENTID_NULL;
    DWORD threadMgrSinkCookie_ = TF_INVALID_COOKIE;
    DWORD openCloseCookie_ = TF_INVALID_COOKIE;
    DWORD conversionCookie_ = TF_INVALID_COOKIE;
    bool keySinkAdvised_ = false;
    // 三種顯示屬性（FC_ATTR_INPUT、CONVERTED、TARGET）的 atom。
    TfGuidAtom attrAtoms_[3] = {TF_INVALID_GUIDATOM, TF_INVALID_GUIDATOM, TF_INVALID_GUIDATOM};

    Microsoft::WRL::ComPtr<ITfComposition> composition_;
    Microsoft::WRL::ComPtr<ITfContext> compositionContext_;

    std::unique_ptr<CoreEngine> engine_;
    CandidateListUI* candidateUi_ = nullptr;
    LangBarButton* langBar_ = nullptr;
    bool langBarAdded_ = false;

    // 打字時發音。
    Speech speech_;
    // 方倉助手的符號面板。
    SymbolPanel panel_;
    // 上一次候選視窗的位置（應用程式回報的座標）與所在視窗：開符號面板時用。
    RECT lastCaret_{};
    HWND lastCaretWnd_ = nullptr;
    bool haveCaret_ = false;
    // 目前的組字區在密碼欄裡（不學習、不發音）。
    bool privateField_ = false;
    // 上一次的組字區已選字、候選清單（判斷「新選了字」「候選游標移動」用）。
    std::wstring lastChosen_;
    size_t lastCandCount_ = 0;
    std::wstring lastFirstCand_;
    UINT lastHighlight_ = 0;

    // 等第二下逗號的執行緒計時器。
    UINT_PTR commaTimer_ = 0;
    // 單按 Shift（按下到放開之間沒有別的鍵）切換中英。
    bool shiftAlone_ = false;
    // 中英切換鍵（選項 ToggleKey）：false = 單按 Shift，true = 單按 Caps Lock。
    bool capsToggle_ = false;
    // 單按 Caps Lock（沒有按著 Shift／Ctrl／Alt，放開前沒有別的鍵）。
    bool capsAlone_ = false;
    // 正在把模式寫進 compartment，忽略自己引起的變更通知。
    bool syncingMode_ = false;
};

}  // namespace fc
