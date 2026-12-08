// SPDX-License-Identifier: GPL-3.0-or-later
#include "Register.h"

#include <msctf.h>
#include <wrl/client.h>

#include <cwchar>

#include "../res/resource.h"
#include "Globals.h"

using Microsoft::WRL::ComPtr;

namespace fc {
namespace {

// 登錄的類別。不登錄 GUID_TFCAT_TIPCAP_SECUREMODE：安全桌面（登入畫面、UAC）v1 不支援。
const GUID* const kCategories[] = {
    &GUID_TFCAT_TIP_KEYBOARD,
    &GUID_TFCAT_DISPLAYATTRIBUTEPROVIDER,
    &GUID_TFCAT_TIPCAP_IMMERSIVESUPPORT,
    &GUID_TFCAT_TIPCAP_SYSTRAYSUPPORT,
    &GUID_TFCAT_TIPCAP_UIELEMENTENABLED,      // 候選清單 UI element（UILess 模式）
    &GUID_TFCAT_TIPCAP_INPUTMODECOMPARTMENT,  // 以 conversion compartment 表示中英、全半形
};

bool ClsidKeyPath(wchar_t* buf, size_t cap) {
    wchar_t clsid[40];
    if (!StringFromGUID2(CLSID_FangCangTextService, clsid, ARRAYSIZE(clsid))) return false;
    return swprintf_s(buf, cap, L"CLSID\\%s", clsid) > 0;
}

bool ModulePath(wchar_t* buf, DWORD cap) {
    DWORD n = GetModuleFileNameW(g_hInst, buf, cap);
    return n > 0 && n < cap;
}

LSTATUS SetString(HKEY key, const wchar_t* name, const wchar_t* value) {
    return RegSetValueExW(key, name, 0, REG_SZ, reinterpret_cast<const BYTE*>(value),
                          static_cast<DWORD>((wcslen(value) + 1) * sizeof(wchar_t)));
}

}  // namespace

HRESULT RegisterComServer() {
    wchar_t keyPath[64], module[MAX_PATH * 2];
    if (!ClsidKeyPath(keyPath, ARRAYSIZE(keyPath)) || !ModulePath(module, ARRAYSIZE(module)))
        return E_FAIL;

    HKEY clsidKey = nullptr;
    LSTATUS st = RegCreateKeyExW(HKEY_CLASSES_ROOT, keyPath, 0, nullptr, REG_OPTION_NON_VOLATILE,
                                 KEY_WRITE, nullptr, &clsidKey, nullptr);
    if (st != ERROR_SUCCESS) return HRESULT_FROM_WIN32(st);
    st = SetString(clsidKey, nullptr, kDescription);

    HKEY inproc = nullptr;
    if (st == ERROR_SUCCESS)
        st = RegCreateKeyExW(clsidKey, L"InprocServer32", 0, nullptr, REG_OPTION_NON_VOLATILE,
                             KEY_WRITE, nullptr, &inproc, nullptr);
    if (st == ERROR_SUCCESS) {
        st = SetString(inproc, nullptr, module);
        if (st == ERROR_SUCCESS) st = SetString(inproc, L"ThreadingModel", L"Apartment");
        RegCloseKey(inproc);
    }
    RegCloseKey(clsidKey);
    return HRESULT_FROM_WIN32(st);
}

void UnregisterComServer() {
    wchar_t keyPath[64];
    if (ClsidKeyPath(keyPath, ARRAYSIZE(keyPath))) RegDeleteTreeW(HKEY_CLASSES_ROOT, keyPath);
}

HRESULT RegisterTsfProfile() {
    wchar_t module[MAX_PATH * 2];
    if (!ModulePath(module, ARRAYSIZE(module))) return E_FAIL;

    ComPtr<ITfInputProcessorProfileMgr> mgr;
    HRESULT hr = CoCreateInstance(CLSID_TF_InputProcessorProfiles, nullptr, CLSCTX_INPROC_SERVER,
                                  IID_PPV_ARGS(&mgr));
    if (FAILED(hr)) return hr;
    // 圖示索引以負的資源 ID 表示「從 DLL 資源載入」。
    return mgr->RegisterProfile(CLSID_FangCangTextService, kLangId, GUID_FangCangProfile,
                                kDescription, static_cast<ULONG>(wcslen(kDescription)), module,
                                static_cast<ULONG>(wcslen(module)),
                                static_cast<UINT>(-IDI_FANGCANG), nullptr, 0, TRUE, 0);
}

void UnregisterTsfProfile() {
    ComPtr<ITfInputProcessorProfileMgr> mgr;
    if (SUCCEEDED(CoCreateInstance(CLSID_TF_InputProcessorProfiles, nullptr, CLSCTX_INPROC_SERVER,
                                   IID_PPV_ARGS(&mgr)))) {
        mgr->UnregisterProfile(CLSID_FangCangTextService, kLangId, GUID_FangCangProfile, 0);
    }
}

HRESULT RegisterTsfCategories() {
    ComPtr<ITfCategoryMgr> mgr;
    HRESULT hr = CoCreateInstance(CLSID_TF_CategoryMgr, nullptr, CLSCTX_INPROC_SERVER,
                                  IID_PPV_ARGS(&mgr));
    if (FAILED(hr)) return hr;
    for (const GUID* cat : kCategories) {
        hr = mgr->RegisterCategory(CLSID_FangCangTextService, *cat, CLSID_FangCangTextService);
        if (FAILED(hr)) return hr;
    }
    return S_OK;
}

void UnregisterTsfCategories() {
    ComPtr<ITfCategoryMgr> mgr;
    if (SUCCEEDED(CoCreateInstance(CLSID_TF_CategoryMgr, nullptr, CLSCTX_INPROC_SERVER,
                                   IID_PPV_ARGS(&mgr)))) {
        for (const GUID* cat : kCategories)
            mgr->UnregisterCategory(CLSID_FangCangTextService, *cat, CLSID_FangCangTextService);
    }
}

}  // namespace fc
