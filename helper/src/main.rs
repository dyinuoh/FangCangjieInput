// SPDX-License-Identifier: GPL-3.0-or-later
//! 方倉助手（FangCang.exe）：常駐在通知區域，定時合併各程式的學習記錄；
//! 視窗裡可以改選項、管理使用者詞、匯入匯出、清除學習資料。
//!
//! 命令列：
//!   FangCang.exe                 開啟視窗（已在執行時叫出原本的視窗）
//!   FangCang.exe --background    只放在通知區域（開機啟動用）
//!   FangCang.exe --speech-settings  打開發音設定（已在執行時叫出原本那份的發音設定）
//!   FangCang.exe --merge         合併一次學習記錄並產生快照後結束（結束代碼 0 = 成功）
//!   FangCang.exe --setup [--add-tip]  安裝程式用：開機啟動、建立使用者資料夾，並可加入輸入法清單
//!   FangCang.exe --cleanup       移除程式用：取消開機啟動、從輸入法清單移除
//!   FangCang.exe --speak-test <文字> [--wav <檔案>]  用目前的語音設定唸一段文字（或存成 WAV）後結束
//!   --user-dir <資料夾>          使用者資料夾（預設 %LOCALAPPDATA%\FangCang）
//!   --system <system.fcd>        系統詞庫（預設為程式旁的 data\system.fcd）
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod panel;
#[cfg(windows)]
mod panel_ui;
#[cfg(windows)]
mod settings;
#[cfg(windows)]
mod setup;
#[cfg(windows)]
mod speech;
#[cfg(windows)]
mod speech_ui;
#[cfg(windows)]
mod ui;
#[cfg(windows)]
mod win;

use std::path::PathBuf;

/// 命令列參數。
#[derive(Debug, Default)]
pub struct Args {
    pub merge: bool,
    pub background: bool,
    pub setup: bool,
    pub add_tip: bool,
    pub cleanup: bool,
    pub user_dir: Option<PathBuf>,
    pub system: Option<PathBuf>,
    pub speak_test: Option<String>,
    pub wav: Option<PathBuf>,
    pub speech_settings: bool,
    /// 開發用：把符號面板畫成 BMP 後結束。
    pub panel_shot: Option<PathBuf>,
    pub panel_view: Option<String>,
    pub panel_scale: Option<f32>,
    pub panel_hover: Option<usize>,
    pub panel_search: Option<String>,
    pub panel_tone: Option<u8>,
}

fn parse_args() -> Args {
    let mut a = Args::default();
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--merge" => a.merge = true,
            "--background" => a.background = true,
            "--setup" => a.setup = true,
            "--add-tip" => a.add_tip = true,
            "--cleanup" => a.cleanup = true,
            "--user-dir" => a.user_dir = it.next().map(PathBuf::from),
            "--system" => a.system = it.next().map(PathBuf::from),
            "--speak-test" => a.speak_test = it.next(),
            "--wav" => a.wav = it.next().map(PathBuf::from),
            "--speech-settings" => a.speech_settings = true,
            "--panel-shot" => a.panel_shot = it.next().map(PathBuf::from),
            "--panel-view" => a.panel_view = it.next(),
            "--panel-scale" => a.panel_scale = it.next().and_then(|s| s.parse().ok()),
            "--panel-hover" => a.panel_hover = it.next().and_then(|s| s.parse().ok()),
            "--panel-search" => a.panel_search = it.next(),
            "--panel-tone" => a.panel_tone = it.next().and_then(|s| s.parse().ok()),
            _ => {}
        }
    }
    a
}

/// 使用者資料夾：--user-dir、環境變數 FANGCANG_USER_DIR，或 %LOCALAPPDATA%\FangCang。
pub fn user_dir(args: &Args) -> PathBuf {
    if let Some(d) = &args.user_dir {
        return d.clone();
    }
    if let Some(d) = std::env::var_os("FANGCANG_USER_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("FangCang")
}

/// 系統詞庫：--system，或程式旁的 data\system.fcd。
pub fn system_dict_path(args: &Args) -> PathBuf {
    if let Some(p) = &args.system {
        return p.clone();
    }
    let exe = std::env::current_exe().unwrap_or_default();
    exe.parent().map(|d| d.join("data").join("system.fcd")).unwrap_or_default()
}

/// 讓商店程式（AppContainer）內的輸入法也能寫入學習記錄、讀取快照：
/// 授權 ALL APPLICATION PACKAGES（S-1-15-2-1）修改使用者資料夾（子項目繼承），
/// 並讀取選項機碼 HKCU\Software\FangCang。
pub fn grant_app_containers(dir: &std::path::Path) {
    #[cfg(windows)]
    {
        settings::grant_app_containers_read();
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new("icacls")
            .arg(dir)
            .args(["/grant", "*S-1-15-2-1:(OI)(CI)M", "/Q"])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
}

fn run_merge(args: &Args) -> i32 {
    use fangcang_helper::merge::{self, Paths};
    use fangcang_helper::store::Store;
    let paths = Paths::new(user_dir(args));
    let result = (|| {
        merge::ensure_dirs(&paths)?;
        grant_app_containers(&paths.dir);
        let system = merge::load_system(&system_dict_path(args))?;
        let mut store = Store::open(&paths.db())?;
        merge::merge(&paths, &mut store, &system, true)
    })();
    match result {
        Ok(_) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

fn main() {
    let args = parse_args();
    if args.merge {
        std::process::exit(run_merge(&args));
    }
    #[cfg(windows)]
    if args.setup {
        std::process::exit(setup::setup(args.add_tip, &user_dir(&args)));
    }
    #[cfg(windows)]
    #[cfg(windows)]
    if let Some(out) = &args.panel_shot {
        let code = match fangcang_helper::merge::load_system(&system_dict_path(&args)) {
            Ok(d) => match panel_ui::snapshot(
                std::sync::Arc::new(d),
                out,
                args.panel_view.as_deref().unwrap_or("最近使用"),
                args.panel_scale.unwrap_or(1.0),
                args.panel_hover,
                args.panel_search.as_deref().unwrap_or(""),
                args.panel_tone.unwrap_or(0),
            ) {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("{e}");
                    1
                }
            },
            Err(e) => {
                eprintln!("{e}");
                1
            }
        };
        std::process::exit(code);
    }
    if let Some(text) = &args.speak_test {
        std::process::exit(speech::speak_test(text, args.wav.as_deref()));
    }
    #[cfg(windows)]
    if args.cleanup {
        std::process::exit(setup::cleanup());
    }
    #[cfg(windows)]
    std::process::exit(ui::run(args));
    #[cfg(not(windows))]
    {
        eprintln!("方倉助手只支援 Windows。");
        std::process::exit(1);
    }
}
