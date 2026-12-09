// SPDX-License-Identifier: GPL-3.0-or-later
//! 發音：接收輸入法經具名管道送來的文字，用 Windows 內建語音（WinRT SpeechSynthesizer）唸出來。
//!
//! 輸入法 DLL 跑在每個打字的程式裡，不自己出聲，只把要唸的文字丟進這裡的管道（不等待、失敗就丟掉）。
//! 這裡有兩條執行緒：
//! - 管道執行緒：建立管道、接收訊息，交給發音執行緒。
//! - 發音執行緒：只唸最新的一則（新的打斷舊的），合成成 WAV 後用 PlaySound 播放。
//!
//! 管道名稱含工作階段編號，同一台電腦的多個使用者互不干擾。管道的安全描述元允許同一使用者、
//! 以及商店程式（AppContainer，低完整性）寫入；拒絕網路上的用戶端。

use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, OnceLock};

use fangcang_core::Dict;
use fangcang_helper::panel_msg;
use fangcang_helper::speech_text::{self, Kind, Learn, Message};
use windows::core::HSTRING;
use windows::Media::SpeechSynthesis::{SpeechSynthesizer, VoiceInformation};
use windows::Storage::Streams::DataReader;
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_MORE_DATA, ERROR_PIPE_CONNECTED, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER};
use windows_sys::Win32::Storage::FileSystem::{ReadFile, FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_MESSAGE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_MESSAGE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId, OpenProcessToken};

use crate::settings;
use crate::win::w;

/// 一則訊息最多幾個位元組（超過的整則丟掉）。
const MAX_MESSAGE: usize = 16384;

/// 管道名稱：`\\.\pipe\FangCangSpeech-<工作階段>`。輸入法 DLL 用同樣的規則。
/// 環境變數 FANGCANG_SPEECH_PIPE 可以換掉（測試用）。
pub fn pipe_name() -> String {
    if let Some(n) = std::env::var_os("FANGCANG_SPEECH_PIPE").filter(|n| !n.is_empty()) {
        return n.to_string_lossy().into_owned();
    }
    let mut session = 0u32;
    // SAFETY: 輸出參數有效。
    unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) };
    format!(r"\\.\pipe\FangCangSpeech-{session}")
}

// ---- 安全描述元 ----

/// 目前使用者的 SID 字串（S-1-5-21-…）。
fn user_sid() -> Option<String> {
    // SAFETY: 標準的權杖查詢；緩衝區大小由第一次呼叫取得。
    unsafe {
        let mut token: HANDLE = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let mut len = 0u32;
        GetTokenInformation(token, TokenUser, null_mut(), 0, &mut len);
        let mut buf = vec![0u8; len as usize];
        let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), len, &mut len) != 0;
        CloseHandle(token);
        if !ok {
            return None;
        }
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut s: *mut u16 = null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut s) == 0 {
            return None;
        }
        let n = (0..).take_while(|&i| *s.add(i) != 0).count();
        let out = String::from_utf16_lossy(std::slice::from_raw_parts(s, n));
        LocalFree(s.cast());
        Some(out)
    }
}

/// 管道的安全描述元（SDDL）：
/// - 目前使用者與 SYSTEM：完全控制（方倉助手要能建立更多管道實例）。
/// - ALL APPLICATION PACKAGES（AC）：只能讀寫資料（FILE_READ_DATA | FILE_WRITE_DATA | FILE_READ_ATTRIBUTES |
///   SYNCHRONIZE；讀是為了收符號面板送回的符號），不能建立管道實例，避免商店程式冒充伺服器。
/// - 低完整性標籤：讓 AppContainer（低完整性）可以寫入。
fn pipe_sddl(user: &str) -> String {
    format!("D:P(A;;GA;;;{user})(A;;GA;;;SY)(A;;0x100083;;;AC)S:(ML;;NW;;;LW)")
}

struct SecurityDescriptor(PSECURITY_DESCRIPTOR);

impl SecurityDescriptor {
    fn new() -> Option<SecurityDescriptor> {
        let sddl = w(&pipe_sddl(&user_sid()?));
        let mut sd: PSECURITY_DESCRIPTOR = null_mut();
        // SAFETY: 有效的 SDDL 字串；成功時 sd 由 LocalFree 釋放。
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut sd, null_mut())
        };
        (ok != 0).then_some(SecurityDescriptor(sd))
    }
}

impl Drop for SecurityDescriptor {
    fn drop(&mut self) {
        // SAFETY: 由 ConvertStringSecurityDescriptorToSecurityDescriptorW 配置。
        unsafe { LocalFree(self.0) };
    }
}

// ---- 管道執行緒 ----

fn create_instance(name: &[u16], sd: &SecurityDescriptor, first: bool) -> Option<HANDLE> {
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: 0,
    };
    // 第一個實例要求名稱沒被別人先建立（避免有程式搶先建立同名管道來收打字內容）。
    let open = PIPE_ACCESS_DUPLEX | if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 };
    // SAFETY: 參數有效。
    let h = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            open,
            PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            4096,
            MAX_MESSAGE as u32,
            0,
            &sa,
        )
    };
    (h != INVALID_HANDLE_VALUE).then_some(h)
}

/// 讀一則訊息；太長或讀取失敗回傳 None。
fn read_message(h: HANDLE) -> Option<String> {
    let mut buf = vec![0u8; MAX_MESSAGE];
    let mut n = 0u32;
    // SAFETY: 緩衝區有效；同步讀取。
    let ok = unsafe { ReadFile(h, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n, null_mut()) } != 0;
    // SAFETY: 只讀錯誤碼。
    if !ok && unsafe { GetLastError() } == ERROR_MORE_DATA {
        return None;
    }
    if !ok || n == 0 {
        return None;
    }
    String::from_utf8(buf[..n as usize].to_vec()).ok()
}

fn serve(tx: Sender<Message>) {
    let name = w(&pipe_name());
    let Some(sd) = SecurityDescriptor::new() else { return };
    let Some(mut next) = create_instance(&name, &sd, true) else { return };
    loop {
        let cur = next;
        // SAFETY: cur 是有效的管道實例；同步等待用戶端連上。
        let connected = unsafe { ConnectNamedPipe(cur, null_mut()) } != 0 || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
        // 先準備好下一個實例，讀訊息的這段時間也能接新的用戶端。
        let Some(n) = create_instance(&name, &sd, false) else {
            // SAFETY: 有效控制代碼。
            unsafe { CloseHandle(cur) };
            return;
        };
        next = n;
        if connected {
            if let Some(msg) = read_message(cur).as_deref().and_then(speech_text::parse) {
                if msg.kind == speech_text::Kind::Panel {
                    // 符號面板：連線留著，之後從這裡把符號送回輸入法。
                    if let Some(rect) = panel_msg::parse_rect(&msg.text) {
                        crate::panel::attach(cur, rect);
                        continue;
                    }
                } else if msg.kind == speech_text::Kind::SymState {
                    crate::panel::set_state(panel_msg::parse_state(&msg.text));
                } else if msg.kind == speech_text::Kind::Open {
                    // 輸入指示器的右鍵選單：請主視窗打開設定（不唸）。
                    match msg.text.as_str() {
                        "settings" => crate::ui::request_show(false),
                        "speech" => crate::ui::request_show(true),
                        _ => {}
                    }
                } else if tx.send(msg).is_err() {
                    return;
                }
            }
        }
        // SAFETY: 有效控制代碼。
        unsafe {
            DisconnectNamedPipe(cur);
            CloseHandle(cur);
        }
    }
}

// ---- 發音執行緒 ----

/// 中文（台灣）語音。
pub fn voices() -> Vec<VoiceInformation> {
    let Ok(all) = SpeechSynthesizer::AllVoices() else { return Vec::new() };
    all.into_iter()
        .filter(|v| v.Language().is_ok_and(|l| l.to_string().eq_ignore_ascii_case("zh-TW")))
        .collect()
}

pub fn voice_name(v: &VoiceInformation) -> String {
    v.DisplayName().map(|s| s.to_string()).unwrap_or_default()
}

pub fn voice_id(v: &VoiceInformation) -> String {
    v.Id().map(|s| s.to_string()).unwrap_or_default()
}

/// 依設定挑語音：有指定且裝著就用它，否則第一個中文（台灣）語音。沒有中文語音時回傳 None（不唸）。
fn pick_voice(wanted: &str) -> Option<VoiceInformation> {
    let all = voices();
    all.iter().find(|v| !wanted.is_empty() && voice_id(v) == wanted).cloned().or_else(|| all.into_iter().next())
}

/// 怎麼唸：每次發音前從登錄讀（便宜，且設定頁改了立刻生效）。
struct Style {
    voice: String,
    rate: f64,
    volume: f64,
    learn: Learn,
}

impl Style {
    fn load() -> Style {
        Style {
            voice: settings::get_string(settings::SPEECH_VOICE),
            rate: f64::from(settings::get(settings::SPEECH_RATE).clamp(50, 300)) / 100.0,
            volume: f64::from(settings::get(settings::SPEECH_VOLUME).min(100)) / 100.0,
            learn: Learn {
                radicals: settings::get(settings::SPEAK_RADICALS) != 0,
                zhuyin: settings::get(settings::SPEAK_ZHUYIN) != 0,
                table: speech_text::table_for_option(settings::get(settings::TABLES)),
            },
        }
    }
}

/// 把文字合成成 WAV（含 RIFF 檔頭）。
pub fn synthesize(text: &str, voice: &str, rate: f64, volume: f64) -> windows::core::Result<Vec<u8>> {
    let synth = SpeechSynthesizer::new()?;
    match pick_voice(voice) {
        Some(v) => synth.SetVoice(&v)?,
        None => return Err(windows::core::Error::from_hresult(windows::core::HRESULT(0x8004_5509_u32 as i32))),
    }
    if let Ok(opts) = synth.Options() {
        let _ = opts.SetSpeakingRate(rate.clamp(0.5, 6.0));
        let _ = opts.SetAudioVolume(volume.clamp(0.0, 1.0));
    }
    let stream = synth.SynthesizeTextToStreamAsync(&HSTRING::from(text))?.join()?;
    let size = stream.Size()? as u32;
    let reader = DataReader::CreateDataReader(&stream)?;
    reader.LoadAsync(size)?.join()?;
    let mut buf = vec![0u8; size as usize];
    reader.ReadBytes(&mut buf)?;
    Ok(buf)
}

/// 正在播放的聲音：PlaySound(SND_MEMORY | SND_ASYNC) 播放期間緩衝區必須一直有效。
static PLAYING: Mutex<Option<Vec<u8>>> = Mutex::new(None);

/// 停掉目前的聲音，播放新的（非同步）。
pub fn play(wav: Vec<u8>) {
    let mut cur = PLAYING.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: 先停掉正在播的（同步），舊緩衝區之後才釋放。
    unsafe { PlaySoundW(null(), null_mut(), 0) };
    *cur = Some(wav);
    let p = cur.as_ref().map_or(null(), |v| v.as_ptr());
    // SAFETY: 緩衝區存在 PLAYING 裡，直到下一次播放前先停掉才換掉。
    unsafe { PlaySoundW(p.cast(), null_mut(), SND_MEMORY | SND_ASYNC | SND_NODEFAULT) };
}

/// 同步播放（命令列試聽用）。
pub fn play_sync(wav: &[u8]) {
    // SAFETY: 同步播放，緩衝區在呼叫期間有效。
    unsafe { PlaySoundW(wav.as_ptr().cast(), null_mut(), SND_MEMORY | SND_NODEFAULT) };
}

fn speak_loop(rx: Receiver<Message>, system: PathBuf) {
    // SAFETY: 這條執行緒自己的 WinRT 初始化。
    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    // 系統詞庫只在第一次需要學習說明時載入。
    let mut dict: Option<Option<Dict>> = None;
    while let Ok(mut msg) = rx.recv() {
        // 新的打斷舊的：只唸最新的一則。
        while let Ok(m) = rx.try_recv() {
            msg = m;
        }
        let style = Style::load();
        let needs_dict = matches!(msg.kind, Kind::Select | Kind::Browse) && (style.learn.radicals || style.learn.zhuyin);
        if needs_dict && dict.is_none() {
            dict = Some(fangcang_helper::merge::load_system(&system).ok());
        }
        let Some(text) = speech_text::compose(&msg, style.learn, dict.as_ref().and_then(|d| d.as_ref())) else {
            continue;
        };
        // 測試用：設了 FANGCANG_SPEECH_LOG 時把要唸的句子寫進這個檔案，不出聲。
        // 平常絕不把打字內容寫到磁碟。
        if let Some(log) = std::env::var_os("FANGCANG_SPEECH_LOG").filter(|p| !p.is_empty()) {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(log) {
                let _ = writeln!(f, "{text}");
            }
            continue;
        }
        if let Ok(wav) = synthesize(&text, &style.voice, style.rate, style.volume) {
            play(wav);
        }
    }
}

static SENDER: OnceLock<Sender<Message>> = OnceLock::new();

/// 啟動管道與發音執行緒（方倉助手開視窗時呼叫一次）。
pub fn start(system: PathBuf) {
    let (tx, rx) = mpsc::channel();
    if SENDER.set(tx.clone()).is_err() {
        return;
    }
    let _ = std::thread::Builder::new().name("speech".into()).spawn(move || speak_loop(rx, system));
    let _ = std::thread::Builder::new().name("speech-pipe".into()).spawn(move || serve(tx));
}

/// 在方倉助手裡直接唸（設定頁的試聽、通知區域切換發音）。
pub fn say(kind: Kind, text: &str) {
    if let Some(tx) = SENDER.get() {
        let _ = tx.send(Message { kind, text: text.to_string() });
    }
}

/// `--speak-test`：用目前的語音設定唸 `text`（原文照唸），或存成 WAV。
/// 結束代碼：0 成功、2 沒有中文（台灣）語音、1 其他錯誤。
pub fn speak_test(text: &str, wav: Option<&std::path::Path>) -> i32 {
    // SAFETY: 主執行緒的 WinRT 初始化。
    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    if voices().is_empty() {
        return 2;
    }
    let style = Style::load();
    match synthesize(text, &style.voice, style.rate, style.volume) {
        Ok(data) => match wav {
            Some(path) => i32::from(std::fs::write(path, &data).is_err()),
            None => {
                play_sync(&data);
                0
            }
        },
        Err(_) => 1,
    }
}
