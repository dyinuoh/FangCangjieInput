// SPDX-License-Identifier: GPL-3.0-or-later
//! 方倉助手的核心（與畫面無關，可單獨測試）：
//! - [`store`]：user.db（SQLite），使用者詞與學習紀錄。
//! - [`merge`]：合併各行程的學習記錄，產生 user.snap。
//! - [`snapshot`]：user.db → user.snap。
//! - [`speech_text`]：發音訊息的格式與要唸的句子。
//! - [`panel_msg`]：符號面板與輸入法之間的訊息。
//! - [`panel_model`]：符號面板的分類與格子。

pub mod merge;
pub mod panel_model;
pub mod panel_msg;
pub mod snapshot;
pub mod speech_text;
pub mod store;

#[cfg(test)]
mod tests;
