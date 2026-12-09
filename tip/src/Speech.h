// SPDX-License-Identifier: GPL-3.0-or-later
// 打字時發音：文字服務只決定「要不要唸、唸什麼」，再把文字經具名管道交給方倉助手去唸。
// 這裡不載入任何語音元件，也絕不等待：管道沒開、寫不進去，就直接丟掉。
#pragma once

#include <windows.h>

#include <string>

namespace fc {

enum class SpeechKind { Commit, Select, Browse, Mode, Toggle };

struct SpeechOptions {
    bool enabled = false;          // Speech：總開關
    bool onCommit = true;          // SpeakOnCommit
    bool onSelect = false;         // SpeakOnSelect
    bool onBrowse = false;         // SpeakOnBrowse
    bool onMode = true;            // SpeakMode
    bool pauseWithReader = true;   // SpeechPauseWithReader
    DWORD hotkey = 1;              // SpeechHotkey：0 不使用、1 Ctrl+Alt+'、2 Ctrl+Alt+;、3 Ctrl+Alt+/、4 Ctrl+Shift+F12
};

// ---- 與方倉助手之間的具名管道（發音與符號面板共用） ----

// 管道名稱：\\.\pipe\FangCangSpeech-<工作階段>；環境變數 FANGCANG_SPEECH_PIPE 可以換掉（整合測試用）。
void HelperPipeName(wchar_t* name, size_t cap);
// 管道的另一端是不是方倉助手（查不到時放行）。
bool HelperServerLooksRight(HANDLE pipe);
// 送一則訊息（UTF-8，一行）：連得上就寫，寫不完就取消；絕不等待方倉助手。送出時回傳 true。
bool SendHelperLine(const std::string& line, bool allowForeground = false) noexcept;
std::string ToUtf8(const std::wstring& s);
std::wstring FromUtf8(const std::string& s);

class Speech {
public:
    // 從 HKCU\Software\FangCang（或 FANGCANG_OPTIONS_KEY）重新讀選項；取得焦點時呼叫。
    void Reload() noexcept;
    const SpeechOptions& options() const noexcept { return opts_; }

    // 這個鍵（加上目前按著的修飾鍵）是不是切換發音的快捷鍵。
    bool IsHotkey(WPARAM vk) const noexcept;
    // 切換總開關、寫回登錄（失敗時只在這個程式裡生效），並唸出「發音開／關」。回傳新的狀態。
    bool Toggle() noexcept;

    // 依選項決定要不要唸；privateField 為真（密碼欄）時一律不唸。只送漢字。
    void Say(SpeechKind kind, const std::wstring& text, bool privateField) noexcept;

    // 只留漢字（英文、數字、標點不唸）。
    static std::wstring HanOnly(const std::wstring& text);

    // 請方倉助手打開主視窗（speechSettings 為真時開發音設定）。助手在執行時經發音管道通知它；
    // 沒在執行時啟動 FangCang.exe（商店程式裡不啟動，因為會被關在 AppContainer 裡）。
    static void OpenHelper(bool speechSettings) noexcept;

private:
    bool Wants(SpeechKind kind) const noexcept;
    SpeechOptions opts_;
};

}  // namespace fc
