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

// {90DB7018-FA73-4266-8D85-6C69B61AABE3} 組字區中已選好的字的顯示屬性。
inline constexpr GUID GUID_FangCangDisplayAttributeConverted = {
    0x90db7018, 0xfa73, 0x4266, {0x8d, 0x85, 0x6c, 0x69, 0xb6, 0x1a, 0xab, 0xe3}};

// {B255FB9D-3D83-4F97-82CD-6CD6FA04535F} 組字區中正在改的字的顯示屬性。
inline constexpr GUID GUID_FangCangDisplayAttributeTarget = {
    0xb255fb9d, 0x3d83, 0x4f97, {0x82, 0xcd, 0x6c, 0xd6, 0xfa, 0x04, 0x53, 0x5f}};

// {91D88DC9-D242-406D-BC1D-E6E9E7477E3B} 候選清單 UI element（UILess 模式用）。
inline constexpr GUID GUID_FangCangCandidateUIElement = {
    0x91d88dc9, 0xd242, 0x406d, {0xbc, 0x1d, 0xe6, 0xe9, 0xe7, 0x47, 0x7e, 0x3b}};

// 繁體中文（台灣）0x0404。
inline constexpr LANGID kLangId = MAKELANGID(LANG_CHINESE, SUBLANG_CHINESE_TRADITIONAL);

inline constexpr wchar_t kDescription[] = L"方倉輸入法";

// 系統詞庫相對於 DLL 所在資料夾的位置。
inline constexpr wchar_t kSystemDictRelPath[] = L"data\\system.fcd";

}  // namespace fc
