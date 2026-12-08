// SPDX-License-Identifier: GPL-3.0-or-later
// 全域常數與 DLL 參考計數。
#pragma once

#include <windows.h>
#include <msctf.h>

namespace fc {

extern HINSTANCE g_hInst;

void DllAddRef();
void DllRelease();
LONG DllRefCount();

// {12EAA442-CE24-4757-8E2A-37F5AAAD9481}
inline constexpr CLSID CLSID_FangCangTextService = {
    0x12eaa442, 0xce24, 0x4757, {0x8e, 0x2a, 0x37, 0xf5, 0xaa, 0xad, 0x94, 0x81}};

// {9B13E31A-A13E-4D9D-8579-BC5A2F69568F}
inline constexpr GUID GUID_FangCangProfile = {
    0x9b13e31a, 0xa13e, 0x4d9d, {0x85, 0x79, 0xbc, 0x5a, 0x2f, 0x69, 0x56, 0x8f}};

// {EA18FC01-082C-4253-9299-867FBDD12E75} 組字區（輸入中）的顯示屬性。
inline constexpr GUID GUID_FangCangDisplayAttributeInput = {
    0xea18fc01, 0x082c, 0x4253, {0x92, 0x99, 0x86, 0x7f, 0xbd, 0xd1, 0x2e, 0x75}};

// 繁體中文（台灣）0x0404。
inline constexpr LANGID kLangId = MAKELANGID(LANG_CHINESE, SUBLANG_CHINESE_TRADITIONAL);

inline constexpr wchar_t kDescription[] = L"方倉輸入法";

// 系統詞庫相對於 DLL 所在資料夾的位置。
inline constexpr wchar_t kSystemDictRelPath[] = L"data\\system.fcd";

}  // namespace fc
