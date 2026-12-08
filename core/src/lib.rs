// SPDX-License-Identifier: GPL-3.0-or-later
//! fangcang-core：方倉輸入法的倉頡引擎。
//!
//! 這個函式庫不依賴 Win32，負責碼表查詢與組字狀態；TSF 文字服務 DLL
//! 透過 [`ffi`] 模組的 C ABI 呼叫它。M0 只做單字查詢：輸入倉頡碼、
//! 空白鍵送出首選字。

pub mod engine;
pub mod fcd;
pub mod ffi;
pub mod radicals;

pub use engine::{Engine, Key, KeyInput};
pub use fcd::{Dict, FcdError, TableId};
