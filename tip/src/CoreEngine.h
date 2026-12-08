// SPDX-License-Identifier: GPL-3.0-or-later
// fangcang-core C ABI 的 C++ 包裝。
#pragma once

#include <windows.h>

#include <memory>
#include <string>

#include "fangcang_core.h"

namespace fc {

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

    std::wstring Preedit() const;
    // 取出並清空待送出的文字。
    std::wstring TakeCommit();

    // 釋放程序共用的詞庫（DLL 卸載時呼叫）。
    static void ReleaseSharedDict() noexcept;

private:
    explicit CoreEngine(FcEngine* e) noexcept : engine_(e) {}
    FcEngine* engine_;
};

// 把 Windows 虛擬鍵碼轉成引擎的按鍵；純修飾鍵等不該交給引擎的鍵回傳 false。
bool TranslateVirtualKey(WPARAM vk, FcKey* out) noexcept;

}  // namespace fc
