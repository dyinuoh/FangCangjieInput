// SPDX-License-Identifier: GPL-3.0-or-later
// fangcang-core C ABI 的 C++ 包裝。
#pragma once

#include <windows.h>

#include <memory>
#include <string>
#include <vector>

#include "fangcang_core.h"

namespace fc {

// 候選視窗的字型；符號表的字型檢查也以它為起點找後援字型。
inline constexpr wchar_t kCandidateFontFamily[] = L"Microsoft JhengHei UI";

// 某一刻的候選清單內容，交給候選視窗與 UILess 介面。
struct CandidateSnapshot {
    std::vector<std::wstring> items;  // 全部候選（不只目前這頁）
    UINT highlight = 0;               // 反白的絕對位置
    UINT pageStart = 0;
    UINT pageLen = 0;
    UINT pageSize = 9;
    std::wstring highlightComment;    // 反白字的倉頡字根
    std::wstring notice;              // 提示訊息（例如手動加詞的結果）；有值時只顯示這一行
    // 符號表：分頁名稱（只有一個時是標題，例如「搜尋」）與目前分頁；不是符號表時為空。
    std::vector<std::wstring> symbolTabs;
    UINT symbolTab = 0;
    // 格式轉換、成語快打模式的標題（例如「格式轉換　Esc 離開」）；有值時沒有候選也要顯示視窗，
    // highlightComment 放提示文字。
    std::wstring title;

    bool isSymbols() const { return !symbolTabs.empty(); }

    // 沒有候選（模式中仍可能有標題要顯示，見 shouldShow）。
    bool empty() const { return items.empty(); }
    // 候選視窗該不該顯示。
    bool shouldShow() const { return !items.empty() || !title.empty(); }
    UINT pageCount() const {
        return pageSize ? static_cast<UINT>((items.size() + pageSize - 1) / pageSize) : 1;
    }
};

// 組字區的完整狀態：文字、游標、每個 UTF-16 單位的顯示屬性（FC_ATTR_*）。
struct PreeditState {
    std::wstring text;
    size_t caret = 0;
    std::vector<uint8_t> attrs;
};

class CoreEngine {
public:
    // 以共用的系統詞庫建立引擎；詞庫載入失敗時回傳 nullptr。
    static std::unique_ptr<CoreEngine> Create() noexcept;
    ~CoreEngine();

    CoreEngine(const CoreEngine&) = delete;
    CoreEngine& operator=(const CoreEngine&) = delete;

    bool TestKey(const FcKey& key) const noexcept;
    bool ProcessKey(const FcKey& key) noexcept;
    bool IsComposing() const noexcept;
    // 清掉一切，不送出。
    void Reset() noexcept;
    // 組字區已選好的字放進待送出文字（丟掉打到一半的碼），其餘清掉。
    void Flush() noexcept;
    // 目前的候選是聯想詞。
    bool IsAssociation() const noexcept;
    // 有「，」（「。」）在等第二下（連按兩下進入成語快打或格式轉換）：約 0.5 秒後要呼叫 Tick。
    bool CommaPending() const noexcept;
    // 時間到了，送出還在等的「，」；組字區或送出文字有變時回傳 true。
    bool Tick() noexcept;
    // 成語快打、格式轉換的功能開著（可以進入模式）。
    bool IdiomEnabled() const noexcept;
    bool ConvertEnabled() const noexcept;
    // 目前的特殊模式（FC_SPECIAL_*）。
    uint32_t SpecialMode() const noexcept;
    // 進入或離開模式（右鍵選單）；狀態有變時回傳 true。
    bool ToggleSpecial(uint32_t mode) noexcept;
    // 取走進出模式的事件（fc_engine_take_mode_event）：0 = 沒有。
    uint32_t TakeModeEvent() noexcept;
    // 打繁出簡（組字區、候選與送出的字轉成簡體）。
    bool SimplifiedEnabled() const noexcept;
    // 開關打繁出簡並存回使用者選項。
    void SetSimplified(bool on) noexcept;

    uint32_t Mode() const noexcept;
    void SetMode(uint32_t mode) noexcept;

    std::wstring Preedit() const;
    PreeditState PreeditDetail() const;
    // 取出並清空待送出的文字。
    std::wstring TakeCommit();
    // 組字區裡已選好的字（不含打到一半的碼）。
    std::wstring ChosenText() const;
    // 手動加詞；回傳 FC_ADD_WORD_*。
    int AddWord(const std::wstring& text) noexcept;

    CandidateSnapshot Candidates() const;
    // 符號表開著。
    bool InSymbols() const noexcept;
    // 方倉助手的符號面板送來的符號：記成最近使用並送出（之後照常 TakeCommit）。
    bool InsertSymbol(const std::wstring& text) noexcept;
    bool SelectCandidate(size_t index) noexcept;
    bool SetHighlight(size_t index) noexcept;

    // 重新讀使用者選項，使用者詞庫快照有變時換上新的（取得焦點時呼叫）。
    void SyncUserData() noexcept;
    // 私密欄位（密碼）：不學習。
    void SetPrivate(bool privateField) noexcept;
    // 把引擎累積的學習記錄寫進 journal。
    void SaveJournal() noexcept;

    // 釋放程序共用的詞庫與使用者快照（DLL 卸載時呼叫）。
    static void ReleaseSharedDict() noexcept;

private:
    explicit CoreEngine(FcEngine* e) noexcept : engine_(e) {}
    FcEngine* engine_;
    uint64_t userGeneration_ = 0;
};

// 本地時間與 UTC 的差（分鐘，台灣為 480）。
int32_t LocalUtcOffsetMinutes() noexcept;

// 讀一個使用者選項（HKCU\Software\FangCang 或 FANGCANG_OPTIONS_KEY 下的 DWORD），沒有設定時回傳 def。
DWORD ReadUserOption(const wchar_t* name, DWORD def) noexcept;

// 把 Windows 虛擬鍵碼轉成引擎的按鍵（以美式鍵盤配置取字元）；
// 純修飾鍵等不該交給引擎的鍵回傳 false。
bool TranslateVirtualKey(WPARAM vk, FcKey* out) noexcept;

}  // namespace fc
