// SPDX-License-Identifier: GPL-3.0-or-later
// fangcang-core C ABI 的 C++ 包裝。
#pragma once

#include <windows.h>

#include <memory>
#include <string>
#include <vector>

#include "fangcang_core.h"

namespace fc {

// 某一刻的候選清單內容，交給候選視窗與 UILess 介面。
struct CandidateSnapshot {
    std::vector<std::wstring> items;  // 全部候選（不只目前這頁）
    UINT highlight = 0;               // 反白的絕對位置
    UINT pageStart = 0;
    UINT pageLen = 0;
    UINT pageSize = 9;
    std::wstring highlightComment;    // 反白字的倉頡字根

    bool empty() const { return items.empty(); }
    UINT pageCount() const {
        return pageSize ? static_cast<UINT>((items.size() + pageSize - 1) / pageSize) : 1;
    }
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
    void Reset() noexcept;

    uint32_t Mode() const noexcept;
    void SetMode(uint32_t mode) noexcept;

    std::wstring Preedit() const;
    // 取出並清空待送出的文字。
    std::wstring TakeCommit();

    CandidateSnapshot Candidates() const;
    bool SelectCandidate(size_t index) noexcept;
    bool SetHighlight(size_t index) noexcept;

    // 釋放程序共用的詞庫（DLL 卸載時呼叫）。
    static void ReleaseSharedDict() noexcept;

private:
    explicit CoreEngine(FcEngine* e) noexcept : engine_(e) {}
    FcEngine* engine_;
};

// 把 Windows 虛擬鍵碼轉成引擎的按鍵（以美式鍵盤配置取字元）；
// 純修飾鍵等不該交給引擎的鍵回傳 false。
bool TranslateVirtualKey(WPARAM vk, FcKey* out) noexcept;

}  // namespace fc
