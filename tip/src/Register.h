// SPDX-License-Identifier: GPL-3.0-or-later
// COM 伺服器與 TSF 輸入法設定檔的註冊（DllRegisterServer 使用）。
#pragma once

#include <windows.h>

namespace fc {

HRESULT RegisterComServer();
void UnregisterComServer();
HRESULT RegisterTsfProfile();
void UnregisterTsfProfile();
HRESULT RegisterTsfCategories();
void UnregisterTsfCategories();

}  // namespace fc
