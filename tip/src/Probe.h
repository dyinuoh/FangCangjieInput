// SPDX-License-Identifier: GPL-3.0-or-later
// M0 原型驗證：在 AppContainer（商店程式）內能否寫入使用者資料夾的學習記錄。
//
// 只有在 %LOCALAPPDATA%\FangCang\journal 資料夾已存在時才動作（由
// installer/dev-setup-userdata.ps1 建立並設定 ACL），每次啟用時附加一行：
//   時間<Tab>pid<Tab>程式檔名<Tab>是否 AppContainer<Tab>activate
// 不記錄任何打字內容。M3 實作正式的學習記錄後移除。
#pragma once

namespace fc {

void ProbeJournalWrite() noexcept;

}  // namespace fc
