// SPDX-License-Identifier: GPL-3.0-or-later
//! fangcang-core：方倉輸入法的倉頡引擎。
//!
//! 這個函式庫不依賴 Win32，負責碼表查詢與組字狀態；TSF 文字服務 DLL
//! 透過 [`ffi`] 模組的 C ABI 呼叫它。目前（M1）支援單字查詢、候選選字、
//! 萬用字元、中英與全半形模式、標點與符號選單。

pub mod convert;
pub mod derive;
pub mod engine;
pub mod fcd;
pub mod idiom;
pub mod learn;
pub mod ffi;
pub mod punct;
pub mod radicals;
pub mod symbols;
pub mod t2s;
pub mod wordcode;

pub use engine::{CandidateItem, Engine, Key, KeyInput, Mode};
pub use fcd::{Dict, FcdError, TableId};
