// SPDX-License-Identifier: GPL-3.0-or-later
// DLL 進入點、類別工廠與自我註冊。
#include <windows.h>
#include <msctf.h>

#include <new>

#include "CandidateWindow.h"
#include "CoreEngine.h"
#include "Globals.h"
#include "Register.h"
#include "TextService.h"

namespace fc {

HINSTANCE g_hInst = nullptr;
static LONG g_dllRef = 0;

void DllAddRef() { InterlockedIncrement(&g_dllRef); }
void DllRelease() { InterlockedDecrement(&g_dllRef); }
LONG DllRefCount() { return g_dllRef; }

namespace {

class ClassFactory final : public IClassFactory {
public:
    STDMETHODIMP QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_INVALIDARG;
        *ppv = nullptr;
        if (riid == IID_IUnknown || riid == IID_IClassFactory) {
            *ppv = static_cast<IClassFactory*>(this);
            AddRef();
            return S_OK;
        }
        return E_NOINTERFACE;
    }
    // 靜態物件：以 DLL 參考計數代替自身的參考計數。
    STDMETHODIMP_(ULONG) AddRef() override {
        DllAddRef();
        return 2;
    }
    STDMETHODIMP_(ULONG) Release() override {
        DllRelease();
        return 1;
    }
    STDMETHODIMP CreateInstance(IUnknown* outer, REFIID riid, void** ppv) override {
        return TextService::CreateInstance(outer, riid, ppv);
    }
    STDMETHODIMP LockServer(BOOL lock) override {
        lock ? DllAddRef() : DllRelease();
        return S_OK;
    }
};

ClassFactory g_factory;

// regsvr32 會先初始化 COM，但安裝程式直接呼叫時不一定；這裡自己處理。
class ComScope {
public:
    ComScope() : hr_(CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED)) {}
    ~ComScope() {
        if (SUCCEEDED(hr_)) CoUninitialize();
    }

private:
    HRESULT hr_;
};

}  // namespace
}  // namespace fc

extern "C" BOOL WINAPI DllMain(HINSTANCE hinst, DWORD reason, LPVOID reserved) {
    switch (reason) {
    case DLL_PROCESS_ATTACH:
        fc::g_hInst = hinst;
        DisableThreadLibraryCalls(hinst);
        break;
    case DLL_PROCESS_DETACH:
        // 程序結束時（reserved != NULL）不做清理，交給作業系統回收。
        if (!reserved) {
            fc::CoreEngine::ReleaseSharedDict();
            fc::CandidateWindow::UnregisterClass();
            fc::SymbolPanel::UnregisterClass();
        }
        break;
    }
    return TRUE;
}

STDAPI DllGetClassObject(REFCLSID rclsid, REFIID riid, void** ppv) {
    if (!ppv) return E_INVALIDARG;
    *ppv = nullptr;
    if (rclsid != fc::CLSID_FangCangTextService) return CLASS_E_CLASSNOTAVAILABLE;
    return fc::g_factory.QueryInterface(riid, ppv);
}

STDAPI DllCanUnloadNow() { return fc::DllRefCount() > 0 ? S_FALSE : S_OK; }

STDAPI DllUnregisterServer() {
    fc::ComScope com;
    fc::UnregisterTsfCategories();
    fc::UnregisterTsfProfile();
    fc::UnregisterComServer();
    return S_OK;
}

STDAPI DllRegisterServer() {
    fc::ComScope com;
    HRESULT hr = fc::RegisterComServer();
    if (SUCCEEDED(hr)) hr = fc::RegisterTsfProfile();
    if (SUCCEEDED(hr)) hr = fc::RegisterTsfCategories();
    if (FAILED(hr)) DllUnregisterServer();
    return hr;
}
