#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use omnishell_core::config::OmniConfig;
use omnishell_core::panic::is_test_mode;
use omnishell_ui::{
    clamp_to_monitor, dpi_scale, empty_working_set, get_theme, init_win32_app, to_wide,
    ThemePalette,
};
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{GlobalFree, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, InvalidateRect,
    LineTo, MoveToEx, RoundRect, SelectObject, SetBkColor, SetBkMode, SetTextColor,
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DT_CENTER,
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK,
    FF_SWISS, FW_BOLD, FW_NORMAL, HFONT, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, SRCCOPY,
    TRANSPARENT,
};
use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, CountClipboardFormats, EmptyClipboard, GetClipboardData, OpenClipboard,
    SetClipboardData,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::UI::Controls::EM_SETCUEBANNER;
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect, GetMessageW,
    GetWindowTextW, LoadCursorW, MoveWindow, PostMessageW, PostQuitMessage, RegisterClassW,
    SendMessageW, SetTimer, SetWindowTextW, ShowWindow, TranslateMessage, EN_CHANGE,
    ES_AUTOHSCROLL, IDC_ARROW, MSG, SW_HIDE, SW_SHOW, WM_APP, WM_COMMAND, WM_CREATE,
    WM_CTLCOLOREDIT, WM_DESTROY, WM_ERASEBKGND, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_PAINT, WM_SETFONT, WM_SIZE, WM_TIMER, WNDCLASSW, WS_BORDER, WS_CHILD, WS_OVERLAPPEDWINDOW,
    WS_TABSTOP, WS_VISIBLE,
};

const APP_CLASS: &str = "OmniShellSwazzCls";
const WM_APP_WORKER: u32 = WM_APP + 301;
const WM_MOUSELEAVE: u32 = 0x02A3;
const TIMER_TRIM: usize = 1;
const CF_UNICODETEXT: u32 = 13;

const IDC_PING_HOST: usize = 4401;
const IDC_PING_PORT: usize = 4402;
const IDC_SCAN_HOST: usize = 4403;
const IDC_SCAN_PORTS: usize = 4404;
const IDC_DNS_HOST: usize = 4405;
const IDC_HASH_TEXT: usize = 4406;
const IDC_HASH_FILE: usize = 4407;

// ---------------- Pure MD5 (RFC 1321) ----------------
pub struct Md5 {
    state: [u32; 4],
    count: u64,
    buf: [u8; 64],
}

impl Md5 {
    pub fn new() -> Self {
        Self {
            state: [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476],
            count: 0,
            buf: [0u8; 64],
        }
    }

    pub fn update(&mut self, input: &[u8]) {
        let mut idx = (self.count & 63) as usize;
        self.count = self.count.wrapping_add(input.len() as u64);
        let mut offset = 0usize;
        if idx > 0 {
            let take = (64 - idx).min(input.len());
            self.buf[idx..idx + take].copy_from_slice(&input[..take]);
            idx += take;
            offset += take;
            if idx == 64 {
                let block = self.buf;
                self.transform(&block);
                idx = 0;
            }
        }
        while offset + 64 <= input.len() {
            let mut block = [0u8; 64];
            block.copy_from_slice(&input[offset..offset + 64]);
            self.transform(&block);
            offset += 64;
        }
        if offset < input.len() {
            let rem = input.len() - offset;
            self.buf[idx..idx + rem].copy_from_slice(&input[offset..]);
        }
    }

    pub fn finalize(mut self) -> [u8; 16] {
        let bit_len = self.count.wrapping_mul(8);
        let idx = (self.count & 63) as usize;
        let pad_len = if idx < 56 { 56 - idx } else { 120 - idx };
        let mut pad = vec![0u8; pad_len];
        pad[0] = 0x80;
        self.update(&pad);
        self.update(&bit_len.to_le_bytes());

        let mut out = [0u8; 16];
        for (i, &w) in self.state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
        }
        out
    }

    fn transform(&mut self, block: &[u8; 64]) {
        const S: [u32; 64] = [
            7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20,
            5, 9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23,
            6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
        ];
        const K: [u32; 64] = [
            0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
            0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
            0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
            0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
            0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
            0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
            0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
            0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
            0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
            0xeb86d391,
        ];
        let mut m = [0u32; 16];
        for i in 0..16 {
            m[i] = u32::from_le_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        let [mut a, mut b, mut c, mut d] = self.state;
        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | ((!b) & d), i),
                16..=31 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | (!d)), (7 * i) % 16),
            };
            let temp = d;
            d = c;
            c = b;
            let sum = a.wrapping_add(f).wrapping_add(K[i]).wrapping_add(m[g]);
            b = b.wrapping_add(sum.rotate_left(S[i]));
            a = temp;
        }
        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
    }
}

pub fn hex_bytes(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

pub fn hash_text(input: &str) -> (String, String) {
    let mut s = Sha256::new();
    s.update(input.as_bytes());
    let sha = hex_bytes(&s.finalize());

    let mut m = Md5::new();
    m.update(input.as_bytes());
    let md5 = hex_bytes(&m.finalize());
    (sha, md5)
}

pub fn hash_file(path: &Path) -> Result<(String, String, u64), String> {
    let f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut reader = std::io::BufReader::new(f);
    let mut sha = Sha256::new();
    let mut md5 = Md5::new();
    let mut total = 0u64;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        sha.update(&buf[..n]);
        md5.update(&buf[..n]);
        total += n as u64;
    }
    Ok((hex_bytes(&sha.finalize()), hex_bytes(&md5.finalize()), total))
}

pub fn generate_guid(uppercase: bool, braces: bool) -> String {
    let mut bytes = [0u8; 16];
    let mut filled = false;
    #[cfg(windows)]
    unsafe {
        let dll = to_wide("advapi32.dll");
        let h = LoadLibraryW(dll.as_ptr());
        if !h.is_null() {
            if let Some(p) = GetProcAddress(h, b"SystemFunction036\0".as_ptr()) {
                let rtl_gen_random: unsafe extern "system" fn(*mut u8, u32) -> u8 =
                    std::mem::transmute(p);
                if rtl_gen_random(bytes.as_mut_ptr(), 16) != 0 {
                    filled = true;
                }
            }
        }
    }
    if !filled {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let mut h = Sha256::new();
        h.update(format!("{nanos}-{}", std::process::id()).as_bytes());
        bytes.copy_from_slice(&h.finalize()[..16]);
    }
    // UUID v4 version & RFC 4122 variant bits
    bytes[6] = (bytes[6] & 0x0F) | 0x40;
    bytes[8] = (bytes[8] & 0x3F) | 0x80;
    let raw = format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3],
        bytes[4], bytes[5], bytes[6], bytes[7],
        bytes[8], bytes[9], bytes[10], bytes[11],
        bytes[12], bytes[13], bytes[14], bytes[15]
    );
    let cased = if uppercase {
        raw.to_ascii_uppercase()
    } else {
        raw
    };
    if braces {
        format!("{{{cased}}}")
    } else {
        cased
    }
}

pub fn parse_ports_spec(spec: &str) -> Result<Vec<u16>, String> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Ok(vec![21, 22, 25, 53, 80, 135, 443, 445, 3306, 3389, 5432, 8080]);
    }
    let mut ports = Vec::new();
    for part in trimmed.split(',') {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        if let Some((a, b)) = p.split_once('-') {
            let start: u16 = a.trim().parse().map_err(|_| format!("Invalid port '{a}'"))?;
            let end: u16 = b.trim().parse().map_err(|_| format!("Invalid port '{b}'"))?;
            if start == 0 || end < start || (end - start) > 2048 {
                return Err("Range must be 1..=65535 and <= 2048 ports".into());
            }
            for port in start..=end {
                ports.push(port);
            }
        } else {
            let port: u16 = p.parse().map_err(|_| format!("Invalid port '{p}'"))?;
            if port == 0 {
                return Err("Port 0 is invalid".into());
            }
            ports.push(port);
        }
    }
    ports.sort_unstable();
    ports.dedup();
    Ok(ports)
}

fn port_service_name(port: u16) -> &'static str {
    match port {
        21 => "FTP",
        22 => "SSH",
        25 => "SMTP",
        53 => "DNS",
        80 => "HTTP",
        135 => "RPC",
        139 => "NetBIOS",
        443 => "HTTPS",
        445 => "SMB",
        3306 => "MySQL",
        3389 => "RDP",
        5432 => "PostgreSQL",
        6379 => "Redis",
        8080 => "HTTP-Alt",
        8443 => "HTTPS-Alt",
        _ => "",
    }
}

#[derive(Debug, Clone)]
struct AdapterInfo {
    name: String,
    addrs: Vec<String>,
    up: bool,
}

#[cfg(windows)]
fn enumerate_adapters() -> Vec<AdapterInfo> {
    use windows_sys::Win32::Foundation::ERROR_BUFFER_OVERFLOW;
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetAdaptersAddresses, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
        GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows_sys::Win32::Networking::WinSock::{
        AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6,
    };

    let mut out = Vec::new();
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size = 16 * 1024u32;
    let mut buf = vec![0u8; size as usize];

    unsafe {
        let mut rc = GetAdaptersAddresses(
            AF_UNSPEC as u32,
            flags,
            std::ptr::null_mut(),
            buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH,
            &mut size,
        );
        if rc == ERROR_BUFFER_OVERFLOW && size > 0 {
            buf.resize(size as usize, 0);
            rc = GetAdaptersAddresses(
                AF_UNSPEC as u32,
                flags,
                std::ptr::null_mut(),
                buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH,
                &mut size,
            );
        }
        if rc == 0 {
            let mut cur = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
            while !cur.is_null() {
                let ad = &*cur;
                let fname = if !ad.FriendlyName.is_null() {
                    let mut len = 0usize;
                    while *ad.FriendlyName.add(len) != 0 && len < 256 {
                        len += 1;
                    }
                    String::from_utf16_lossy(std::slice::from_raw_parts(ad.FriendlyName, len))
                } else {
                    "Adapter".to_string()
                };

                let mut addrs = Vec::new();
                let mut u = ad.FirstUnicastAddress;
                while !u.is_null() {
                    let ua = &*u;
                    if !ua.Address.lpSockaddr.is_null() {
                        let sa = &*ua.Address.lpSockaddr;
                        if sa.sa_family == AF_INET as u16 {
                            let sin = &*(ua.Address.lpSockaddr as *const SOCKADDR_IN);
                            let ip = Ipv4Addr::from(sin.sin_addr.S_un.S_addr.to_ne_bytes());
                            if !ip.is_loopback() {
                                addrs.push(format!("{ip}/{}", ua.OnLinkPrefixLength));
                            }
                        } else if sa.sa_family == AF_INET6 as u16 {
                            let sin6 = &*(ua.Address.lpSockaddr as *const SOCKADDR_IN6);
                            let ip6 = Ipv6Addr::from(sin6.sin6_addr.u.Byte);
                            if !ip6.is_loopback() {
                                addrs.push(format!("{ip6}/{}", ua.OnLinkPrefixLength));
                            }
                        }
                    }
                    u = ua.Next;
                }
                let up = ad.OperStatus == 1; // IfOperStatusUp
                if !addrs.is_empty() {
                    out.push(AdapterInfo {
                        name: fname,
                        addrs,
                        up,
                    });
                }
                cur = ad.Next;
            }
        }
    }
    out
}

#[cfg(not(windows))]
fn enumerate_adapters() -> Vec<AdapterInfo> {
    Vec::new()
}

fn run_tcp_ping(host: &str, port: u16) -> String {
    let resolved: Vec<SocketAddr> = match format!("{host}:{port}").to_socket_addrs() {
        Ok(it) => it.collect(),
        Err(e) => return format!("Resolve error: {e}"),
    };
    let Some(&addr) = resolved.first() else {
        return "No address resolved".into();
    };
    let mut rtts = Vec::new();
    let mut fails = 0usize;
    for _ in 0..4 {
        let t0 = Instant::now();
        match TcpStream::connect_timeout(&addr, Duration::from_millis(1200)) {
            Ok(_) => rtts.push(t0.elapsed().as_secs_f64() * 1000.0),
            Err(_) => fails += 1,
        }
    }
    if rtts.is_empty() {
        format!("Timeout/Refused to {addr} (4/4 failed)")
    } else {
        let min = rtts.iter().copied().fold(f64::INFINITY, f64::min);
        let max = rtts.iter().copied().fold(0.0, f64::max);
        let avg = rtts.iter().sum::<f64>() / rtts.len() as f64;
        format!(
            "{addr}: {}/4 ok | min {min:.1}ms  avg {avg:.1}ms  max {max:.1}ms{}",
            rtts.len(),
            if fails > 0 {
                format!("  ({fails} failed)")
            } else {
                String::new()
            }
        )
    }
}

fn run_port_scan(host: &str, spec: &str) -> String {
    let ports = match parse_ports_spec(spec) {
        Ok(p) => p,
        Err(e) => return e,
    };
    let ip: IpAddr = match format!("{host}:80")
        .to_socket_addrs()
        .ok()
        .and_then(|mut it| it.next().map(|s| s.ip()))
    {
        Some(ip) => ip,
        None => return format!("DNS failed for '{host}'"),
    };

    let mut open = Vec::new();
    for chunk in ports.chunks(32) {
        let handles: Vec<_> = chunk
            .iter()
            .map(|&p| {
                std::thread::spawn(move || {
                    let addr = SocketAddr::new(ip, p);
                    TcpStream::connect_timeout(&addr, Duration::from_millis(280))
                        .ok()
                        .map(|_| p)
                })
            })
            .collect();
        for h in handles {
            if let Ok(Some(p)) = h.join() {
                open.push(p);
            }
        }
    }
    open.sort_unstable();
    if open.is_empty() {
        format!("{ip}: 0/{} ports open", ports.len())
    } else {
        let labels: Vec<String> = open
            .iter()
            .map(|&p| {
                let svc = port_service_name(p);
                if svc.is_empty() {
                    p.to_string()
                } else {
                    format!("{p} ({svc})")
                }
            })
            .collect();
        format!("Open ({}): {}", open.len(), labels.join(", "))
    }
}

fn run_dns_lookup(host: &str) -> String {
    match format!("{}:80", host.trim()).to_socket_addrs() {
        Ok(it) => {
            let mut ips: Vec<String> = it.map(|s| s.ip().to_string()).collect();
            ips.sort();
            ips.dedup();
            if ips.is_empty() {
                "No records found".into()
            } else {
                ips.join(", ")
            }
        }
        Err(e) => format!("DNS error: {e}"),
    }
}

enum WorkerCmd {
    RefreshAdapters,
    Ping(String, u16),
    Scan(String, String),
    Dns(String),
    HashFile(String),
    Quit,
}

enum WorkerMsg {
    Adapters(Vec<AdapterInfo>),
    PingResult(String),
    ScanResult(String),
    DnsResult(String),
    FileHashResult(Result<(String, String, u64), String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HitId {
    RefreshAdapters,
    CopyAdapters,
    RunPing,
    RunScan,
    RunDns,
    CopyDns,
    HashTextBtn,
    BrowseFileBtn,
    HashFileBtn,
    CopyShaBtn,
    CopyMd5Btn,
    GenGuidBtn,
    ToggleGuidUpper,
    ToggleGuidBraces,
    CopyGuidBtn,
    RefreshClipBtn,
    StripClipBtn,
    ClearClipBtn,
}

struct HitRect {
    rect: RECT,
    id: HitId,
}

struct SwazzState {
    theme_id: String,
    adapters: Vec<AdapterInfo>,
    ping_out: String,
    scan_out: String,
    dns_out: String,
    sha256_out: String,
    md5_out: String,
    hash_meta: String,
    guid_out: String,
    guid_upper: bool,
    guid_braces: bool,
    clip_preview: String,
    clip_formats: i32,
    status: String,

    ping_host_edit: HWND,
    ping_port_edit: HWND,
    scan_host_edit: HWND,
    scan_ports_edit: HWND,
    dns_host_edit: HWND,
    hash_text_edit: HWND,
    hash_file_edit: HWND,
    edit_font: HFONT,
    edit_bg_brush: isize,

    scroll_y: i32,
    hits: Vec<HitRect>,
    hovered: Option<HitId>,
    tracking_leave: bool,

    worker_tx: Sender<WorkerCmd>,
    worker_rx: Receiver<WorkerMsg>,
}

thread_local! {
    static STATE: RefCell<Option<SwazzState>> = const { RefCell::new(None) };
}

fn attach_console_if_cli() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() > 1 {
        unsafe {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

fn main() {
    attach_console_if_cli();
    init_win32_app();
    let cfg = OmniConfig::load();
    if is_test_mode() {
        let _ = cfg.theme_id.as_str();
        return;
    }

    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let cls = to_wide(APP_CLASS);
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: std::ptr::null_mut(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls.as_ptr(),
        };
        RegisterClassW(&wc);

        let w = dpi_scale(std::ptr::null_mut(), 1060);
        let h = dpi_scale(std::ptr::null_mut(), 720);
        let rc = clamp_to_monitor(RECT {
            left: 100,
            top: 60,
            right: 100 + w,
            bottom: 60 + h,
        });

        let hwnd = CreateWindowExW(
            0,
            cls.as_ptr(),
            to_wide("OmniShell SWAZZ Net & Dev Toolkit").as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            rc.left,
            rc.top,
            rc.right - rc.left,
            rc.bottom - rc.top,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return;
        }

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn spawn_worker(hwnd: HWND) -> (Sender<WorkerCmd>, Receiver<WorkerMsg>) {
    let (cmd_tx, cmd_rx) = mpsc::channel::<WorkerCmd>();
    let (msg_tx, msg_rx) = mpsc::channel::<WorkerMsg>();
    let hwnd_raw = hwnd as usize;

    std::thread::spawn(move || {
        let _ = msg_tx.send(WorkerMsg::Adapters(enumerate_adapters()));
        unsafe { PostMessageW(hwnd_raw as HWND, WM_APP_WORKER, 0, 0) };

        while let Ok(cmd) = cmd_rx.recv() {
            match cmd {
                WorkerCmd::RefreshAdapters => {
                    let _ = msg_tx.send(WorkerMsg::Adapters(enumerate_adapters()));
                }
                WorkerCmd::Ping(host, port) => {
                    let _ = msg_tx.send(WorkerMsg::PingResult(run_tcp_ping(&host, port)));
                }
                WorkerCmd::Scan(host, spec) => {
                    let _ = msg_tx.send(WorkerMsg::ScanResult(run_port_scan(&host, &spec)));
                }
                WorkerCmd::Dns(host) => {
                    let _ = msg_tx.send(WorkerMsg::DnsResult(run_dns_lookup(&host)));
                }
                WorkerCmd::HashFile(path) => {
                    let _ = msg_tx.send(WorkerMsg::FileHashResult(hash_file(Path::new(&path))));
                }
                WorkerCmd::Quit => break,
            }
            unsafe { PostMessageW(hwnd_raw as HWND, WM_APP_WORKER, 0, 0) };
        }
    });

    (cmd_tx, msg_rx)
}

unsafe fn read_edit(eh: HWND) -> String {
    let mut buf = [0u16; 1024];
    let n = GetWindowTextW(eh, buf.as_mut_ptr(), buf.len() as i32);
    if n <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

unsafe fn copy_clipboard(hwnd: HWND, text: &str) {
    let wide = to_wide(text);
    let hmem = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2);
    if hmem.is_null() {
        return;
    }
    let ptr = GlobalLock(hmem) as *mut u16;
    if !ptr.is_null() {
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
        GlobalUnlock(hmem);
        if OpenClipboard(hwnd) != 0 {
            EmptyClipboard();
            SetClipboardData(CF_UNICODETEXT, hmem);
            CloseClipboard();
            return;
        }
    }
    let _ = GlobalFree(hmem);
}

unsafe fn inspect_clipboard(hwnd: HWND) -> (String, i32) {
    let count = CountClipboardFormats();
    if OpenClipboard(hwnd) == 0 {
        return ("(Clipboard busy)".into(), count);
    }
    let h = GetClipboardData(CF_UNICODETEXT);
    let text = if !h.is_null() {
        let ptr = GlobalLock(h) as *const u16;
        if !ptr.is_null() {
            let mut len = 0usize;
            while *ptr.add(len) != 0 && len < 4096 {
                len += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
            GlobalUnlock(h);
            s
        } else {
            String::new()
        }
    } else {
        String::new()
    };
    CloseClipboard();
    (text, count)
}

unsafe fn make_font(hwnd: HWND, pt: i32, bold: bool) -> HFONT {
    let face = to_wide("Segoe UI");
    CreateFontW(
        -dpi_scale(hwnd, pt),
        0,
        0,
        0,
        if bold { FW_BOLD } else { FW_NORMAL } as i32,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32,
        CLIP_DEFAULT_PRECIS as u32,
        CLEARTYPE_QUALITY as u32,
        (DEFAULT_PITCH | FF_SWISS) as u32,
        face.as_ptr(),
    )
}

struct CardLayout {
    ping_host: RECT,
    ping_port: RECT,
    scan_host: RECT,
    scan_ports: RECT,
    dns_host: RECT,
    hash_text: RECT,
    hash_file: RECT,
    c_adapters: RECT,
    c_ping: RECT,
    c_scan: RECT,
    c_dns: RECT,
    c_hash: RECT,
    c_guid: RECT,
    c_clip: RECT,
    max_scroll: i32,
}

fn compute_layout(hwnd: HWND, w: i32, h: i32, scroll_y: i32) -> CardLayout {
    let s = |px: i32| dpi_scale(hwnd, px);
    let pad = s(12);
    let gap = s(10);
    let hdr_h = s(48);
    let status_h = s(24);
    let col_w = ((w - pad * 2 - gap) / 2).max(s(280));
    let left_x = pad;
    let right_x = pad + col_w + gap;

    let y_start = hdr_h + s(10) - scroll_y;

    // Left column cards
    let c_adapters = RECT { left: left_x, top: y_start, right: left_x + col_w, bottom: y_start + s(150) };
    let c_ping = RECT { left: left_x, top: c_adapters.bottom + gap, right: left_x + col_w, bottom: c_adapters.bottom + gap + s(122) };
    let c_scan = RECT { left: left_x, top: c_ping.bottom + gap, right: left_x + col_w, bottom: c_ping.bottom + gap + s(142) };
    let c_dns = RECT { left: left_x, top: c_scan.bottom + gap, right: left_x + col_w, bottom: c_scan.bottom + gap + s(120) };

    // Right column cards
    let c_hash = RECT { left: right_x, top: y_start, right: right_x + col_w, bottom: y_start + s(248) };
    let c_guid = RECT { left: right_x, top: c_hash.bottom + gap, right: right_x + col_w, bottom: c_hash.bottom + gap + s(132) };
    let c_clip = RECT { left: right_x, top: c_guid.bottom + gap, right: right_x + col_w, bottom: c_guid.bottom + gap + s(164) };

    let total_bottom = (c_dns.bottom.max(c_clip.bottom) + scroll_y) + pad;
    let max_scroll = (total_bottom - (h - status_h)).max(0);

    let eh = s(26);
    let ping_host = RECT { left: c_ping.left + s(12), top: c_ping.top + s(40), right: c_ping.right - s(170), bottom: c_ping.top + s(40) + eh };
    let ping_port = RECT { left: ping_host.right + s(6), top: c_ping.top + s(40), right: ping_host.right + s(6) + s(62), bottom: c_ping.top + s(40) + eh };

    let scan_host = RECT { left: c_scan.left + s(12), top: c_scan.top + s(40), right: c_scan.left + s(12) + s(140), bottom: c_scan.top + s(40) + eh };
    let scan_ports = RECT { left: scan_host.right + s(6), top: c_scan.top + s(40), right: c_scan.right - s(96), bottom: c_scan.top + s(40) + eh };

    let dns_host = RECT { left: c_dns.left + s(12), top: c_dns.top + s(40), right: c_dns.right - s(170), bottom: c_dns.top + s(40) + eh };

    let hash_text = RECT { left: c_hash.left + s(12), top: c_hash.top + s(40), right: c_hash.right - s(106), bottom: c_hash.top + s(40) + eh };
    let hash_file = RECT { left: c_hash.left + s(12), top: c_hash.top + s(74), right: c_hash.right - s(176), bottom: c_hash.top + s(74) + eh };

    CardLayout {
        ping_host,
        ping_port,
        scan_host,
        scan_ports,
        dns_host,
        hash_text,
        hash_file,
        c_adapters,
        c_ping,
        c_scan,
        c_dns,
        c_hash,
        c_guid,
        c_clip,
        max_scroll,
    }
}

unsafe fn layout_edits(hwnd: HWND) {
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    let w = (rc.right - rc.left).max(400);
    let h = (rc.bottom - rc.top).max(300);
    let s = |px: i32| dpi_scale(hwnd, px);
    let hdr_h = s(48);
    let status_top = h - s(24);

    let info = STATE.with(|c| {
        let b = c.borrow();
        let st = b.as_ref()?;
        Some((
            st.scroll_y,
            [
                st.ping_host_edit,
                st.ping_port_edit,
                st.scan_host_edit,
                st.scan_ports_edit,
                st.dns_host_edit,
                st.hash_text_edit,
                st.hash_file_edit,
            ],
        ))
    });
    let Some((scroll_y, edits)) = info else {
        return;
    };
    let lay = compute_layout(hwnd, w, h, scroll_y);
    let rects = [
        lay.ping_host,
        lay.ping_port,
        lay.scan_host,
        lay.scan_ports,
        lay.dns_host,
        lay.hash_text,
        lay.hash_file,
    ];
    for (eh, r) in edits.into_iter().zip(rects.into_iter()) {
        if r.top >= hdr_h && r.bottom <= status_top {
            MoveWindow(eh, r.left, r.top, (r.right - r.left).max(40), (r.bottom - r.top).max(20), 1);
            ShowWindow(eh, SW_SHOW);
        } else {
            ShowWindow(eh, SW_HIDE);
        }
    }
}

unsafe fn draw_card_box(
    hdc: windows_sys::Win32::Graphics::Gdi::HDC,
    hwnd: HWND,
    rc: RECT,
    title: &str,
    accent: u32,
    pal: &ThemePalette,
    font_title: HFONT,
) {
    let s = |px: i32| dpi_scale(hwnd, px);
    let br = CreateSolidBrush(pal.card);
    let pen = CreatePen(PS_SOLID, 1, pal.border);
    let ob = SelectObject(hdc, br as _);
    let op = SelectObject(hdc, pen as _);
    RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, s(10), s(10));
    SelectObject(hdc, ob);
    SelectObject(hdc, op);
    DeleteObject(br as _);
    DeleteObject(pen as _);

    // Accent bar
    let abr = CreateSolidBrush(accent);
    let apen = CreatePen(PS_SOLID, 1, accent);
    let ob2 = SelectObject(hdc, abr as _);
    let op2 = SelectObject(hdc, apen as _);
    RoundRect(hdc, rc.left + 1, rc.top + s(8), rc.left + s(4), rc.bottom - s(8), s(2), s(2));
    SelectObject(hdc, ob2);
    SelectObject(hdc, op2);
    DeleteObject(abr as _);
    DeleteObject(apen as _);

    let of = SelectObject(hdc, font_title as _);
    SetTextColor(hdc, pal.text);
    let mut tr = RECT {
        left: rc.left + s(12),
        top: rc.top + s(8),
        right: rc.right - s(100),
        bottom: rc.top + s(32),
    };
    let tw = to_wide(title);
    DrawTextW(hdc, tw.as_ptr(), (tw.len() - 1) as i32, &mut tr, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    SelectObject(hdc, of);
}

unsafe fn draw_btn(
    hdc: windows_sys::Win32::Graphics::Gdi::HDC,
    hwnd: HWND,
    rect: RECT,
    label: &str,
    active: bool,
    hovered: bool,
    pal: &ThemePalette,
    font: HFONT,
) {
    let r = dpi_scale(hwnd, 6);
    let fill = if active {
        pal.accent
    } else if hovered {
        pal.hover
    } else {
        pal.panel
    };
    let border = if active || hovered { pal.accent2 } else { pal.border };
    let br = CreateSolidBrush(fill);
    let pen = CreatePen(PS_SOLID, 1, border);
    let ob = SelectObject(hdc, br as _);
    let op = SelectObject(hdc, pen as _);
    RoundRect(hdc, rect.left, rect.top, rect.right, rect.bottom, r, r);
    SelectObject(hdc, ob);
    SelectObject(hdc, op);
    DeleteObject(br as _);
    DeleteObject(pen as _);

    let of = SelectObject(hdc, font as _);
    SetTextColor(
        hdc,
        if active {
            omnishell_ui::rgb(255, 255, 255)
        } else {
            pal.text
        },
    );
    let mut tr = rect;
    let w = to_wide(label);
    DrawTextW(hdc, w.as_ptr(), (w.len() - 1) as i32, &mut tr, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    SelectObject(hdc, of);
}

unsafe fn paint_window(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    let w = (rc.right - rc.left).max(1);
    let h = (rc.bottom - rc.top).max(1);

    let mem_dc = CreateCompatibleDC(hdc);
    let mem_bmp = CreateCompatibleBitmap(hdc, w, h);
    let old_bmp = SelectObject(mem_dc, mem_bmp as _);

    STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(st) = borrow.as_mut() else {
            return;
        };
        st.hits.clear();
        let pal = get_theme(&st.theme_id);
        let s = |px: i32| dpi_scale(hwnd, px);

        let bg_br = CreateSolidBrush(pal.bg);
        FillRect(mem_dc, &rc, bg_br);
        DeleteObject(bg_br as _);

        let font_hdr = make_font(hwnd, 16, true);
        let font_title = make_font(hwnd, 13, true);
        let font_reg = make_font(hwnd, 12, false);
        let font_sm = make_font(hwnd, 11, false);
        let old_bk = SetBkMode(mem_dc, TRANSPARENT as i32);

        let lay = compute_layout(hwnd, w, h, st.scroll_y);
        st.scroll_y = st.scroll_y.clamp(0, lay.max_scroll);

        // 1. Local / Adapter IP Card
        draw_card_box(mem_dc, hwnd, lay.c_adapters, "Local & Adapter IPs", pal.accent, pal, font_title);
        let r_ref = RECT { left: lay.c_adapters.right - s(148), top: lay.c_adapters.top + s(8), right: lay.c_adapters.right - s(76), bottom: lay.c_adapters.top + s(32) };
        let r_cpy = RECT { left: lay.c_adapters.right - s(70), top: lay.c_adapters.top + s(8), right: lay.c_adapters.right - s(10), bottom: lay.c_adapters.top + s(32) };
        draw_btn(mem_dc, hwnd, r_ref, "Refresh", false, st.hovered == Some(HitId::RefreshAdapters), pal, font_sm);
        draw_btn(mem_dc, hwnd, r_cpy, "Copy", false, st.hovered == Some(HitId::CopyAdapters), pal, font_sm);
        st.hits.push(HitRect { rect: r_ref, id: HitId::RefreshAdapters });
        st.hits.push(HitRect { rect: r_cpy, id: HitId::CopyAdapters });

        let mut ay = lay.c_adapters.top + s(38);
        let of = SelectObject(mem_dc, font_sm as _);
        if st.adapters.is_empty() {
            SetTextColor(mem_dc, pal.muted);
            let mut ar = RECT { left: lay.c_adapters.left + s(12), top: ay, right: lay.c_adapters.right - s(12), bottom: ay + s(24) };
            let w0 = to_wide("Enumerating network adapters...");
            DrawTextW(mem_dc, w0.as_ptr(), (w0.len() - 1) as i32, &mut ar, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        } else {
            for ad in st.adapters.iter().take(4) {
                SetTextColor(mem_dc, if ad.up { pal.ok } else { pal.muted });
                let mut ar = RECT { left: lay.c_adapters.left + s(12), top: ay, right: lay.c_adapters.right - s(12), bottom: ay + s(22) };
                let line = format!("{}: {}", ad.name, ad.addrs.join(", "));
                let aw = to_wide(&line);
                DrawTextW(mem_dc, aw.as_ptr(), (aw.len() - 1) as i32, &mut ar, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
                ay += s(24);
            }
        }
        SelectObject(mem_dc, of);

        // 2. Ping & Latency Card
        draw_card_box(mem_dc, hwnd, lay.c_ping, "Ping & Latency (TCP Probe)", pal.accent2, pal, font_title);
        let pbtn = RECT { left: lay.ping_port.right + s(6), top: lay.ping_port.top, right: lay.c_ping.right - s(12), bottom: lay.ping_port.bottom };
        draw_btn(mem_dc, hwnd, pbtn, "Ping 4x", true, st.hovered == Some(HitId::RunPing), pal, font_sm);
        st.hits.push(HitRect { rect: pbtn, id: HitId::RunPing });
        SelectObject(mem_dc, font_sm as _);
        SetTextColor(mem_dc, pal.text);
        let mut pout = RECT { left: lay.c_ping.left + s(12), top: lay.ping_host.bottom + s(10), right: lay.c_ping.right - s(12), bottom: lay.c_ping.bottom - s(8) };
        let pw = to_wide(&st.ping_out);
        DrawTextW(mem_dc, pw.as_ptr(), (pw.len() - 1) as i32, &mut pout, DT_LEFT | DT_WORDBREAK | DT_NOPREFIX);

        // 3. TCP Port Scanner Card
        draw_card_box(mem_dc, hwnd, lay.c_scan, "TCP Port Scanner", pal.accent, pal, font_title);
        let sbtn = RECT { left: lay.scan_ports.right + s(6), top: lay.scan_ports.top, right: lay.c_scan.right - s(12), bottom: lay.scan_ports.bottom };
        draw_btn(mem_dc, hwnd, sbtn, "Scan", true, st.hovered == Some(HitId::RunScan), pal, font_sm);
        st.hits.push(HitRect { rect: sbtn, id: HitId::RunScan });
        SelectObject(mem_dc, font_sm as _);
        SetTextColor(mem_dc, pal.text);
        let mut sout = RECT { left: lay.c_scan.left + s(12), top: lay.scan_host.bottom + s(10), right: lay.c_scan.right - s(12), bottom: lay.c_scan.bottom - s(8) };
        let sw = to_wide(&st.scan_out);
        DrawTextW(mem_dc, sw.as_ptr(), (sw.len() - 1) as i32, &mut sout, DT_LEFT | DT_WORDBREAK | DT_NOPREFIX);

        // 4. DNS Lookup Card
        draw_card_box(mem_dc, hwnd, lay.c_dns, "DNS Lookup", pal.ok, pal, font_title);
        let dbtn = RECT { left: lay.dns_host.right + s(6), top: lay.dns_host.top, right: lay.dns_host.right + s(6) + s(78), bottom: lay.dns_host.bottom };
        let dcpy = RECT { left: dbtn.right + s(6), top: lay.dns_host.top, right: lay.c_dns.right - s(12), bottom: lay.dns_host.bottom };
        draw_btn(mem_dc, hwnd, dbtn, "Lookup", true, st.hovered == Some(HitId::RunDns), pal, font_sm);
        draw_btn(mem_dc, hwnd, dcpy, "Copy", false, st.hovered == Some(HitId::CopyDns), pal, font_sm);
        st.hits.push(HitRect { rect: dbtn, id: HitId::RunDns });
        st.hits.push(HitRect { rect: dcpy, id: HitId::CopyDns });
        SelectObject(mem_dc, font_sm as _);
        SetTextColor(mem_dc, pal.text);
        let mut dout = RECT { left: lay.c_dns.left + s(12), top: lay.dns_host.bottom + s(10), right: lay.c_dns.right - s(12), bottom: lay.c_dns.bottom - s(8) };
        let dw = to_wide(&st.dns_out);
        DrawTextW(mem_dc, dw.as_ptr(), (dw.len() - 1) as i32, &mut dout, DT_LEFT | DT_WORDBREAK | DT_NOPREFIX);

        // 5. SHA-256 / MD5 Hasher Card
        draw_card_box(mem_dc, hwnd, lay.c_hash, "SHA-256 / MD5 File & Text Hasher", pal.accent2, pal, font_title);
        let htxt_btn = RECT { left: lay.hash_text.right + s(6), top: lay.hash_text.top, right: lay.c_hash.right - s(12), bottom: lay.hash_text.bottom };
        let hbrw_btn = RECT { left: lay.hash_file.right + s(6), top: lay.hash_file.top, right: lay.hash_file.right + s(6) + s(74), bottom: lay.hash_file.bottom };
        let hfil_btn = RECT { left: hbrw_btn.right + s(6), top: lay.hash_file.top, right: lay.c_hash.right - s(12), bottom: lay.hash_file.bottom };
        draw_btn(mem_dc, hwnd, htxt_btn, "Hash Text", true, st.hovered == Some(HitId::HashTextBtn), pal, font_sm);
        draw_btn(mem_dc, hwnd, hbrw_btn, "Browse", false, st.hovered == Some(HitId::BrowseFileBtn), pal, font_sm);
        draw_btn(mem_dc, hwnd, hfil_btn, "Hash File", true, st.hovered == Some(HitId::HashFileBtn), pal, font_sm);
        st.hits.push(HitRect { rect: htxt_btn, id: HitId::HashTextBtn });
        st.hits.push(HitRect { rect: hbrw_btn, id: HitId::BrowseFileBtn });
        st.hits.push(HitRect { rect: hfil_btn, id: HitId::HashFileBtn });

        SelectObject(mem_dc, font_sm as _);
        SetTextColor(mem_dc, pal.muted);
        let mut hm = RECT { left: lay.c_hash.left + s(12), top: lay.hash_file.bottom + s(8), right: lay.c_hash.right - s(12), bottom: lay.hash_file.bottom + s(28) };
        let hmw = to_wide(&st.hash_meta);
        DrawTextW(mem_dc, hmw.as_ptr(), (hmw.len() - 1) as i32, &mut hm, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);

        let sha_y = lay.hash_file.bottom + s(32);
        let csha = RECT { left: lay.c_hash.right - s(92), top: sha_y, right: lay.c_hash.right - s(12), bottom: sha_y + s(24) };
        draw_btn(mem_dc, hwnd, csha, "Copy SHA", false, st.hovered == Some(HitId::CopyShaBtn), pal, font_sm);
        st.hits.push(HitRect { rect: csha, id: HitId::CopyShaBtn });
        SetTextColor(mem_dc, pal.text);
        let mut sh_r = RECT { left: lay.c_hash.left + s(12), top: sha_y, right: csha.left - s(8), bottom: sha_y + s(34) };
        let sh_w = to_wide(&format!("SHA-256: {}", st.sha256_out));
        DrawTextW(mem_dc, sh_w.as_ptr(), (sh_w.len() - 1) as i32, &mut sh_r, DT_LEFT | DT_WORDBREAK | DT_NOPREFIX);

        let md5_y = sha_y + s(40);
        let cmd5 = RECT { left: lay.c_hash.right - s(92), top: md5_y, right: lay.c_hash.right - s(12), bottom: md5_y + s(24) };
        draw_btn(mem_dc, hwnd, cmd5, "Copy MD5", false, st.hovered == Some(HitId::CopyMd5Btn), pal, font_sm);
        st.hits.push(HitRect { rect: cmd5, id: HitId::CopyMd5Btn });
        SetTextColor(mem_dc, pal.accent2);
        let mut md_r = RECT { left: lay.c_hash.left + s(12), top: md5_y, right: cmd5.left - s(8), bottom: md5_y + s(26) };
        let md_w = to_wide(&format!("MD5: {}", st.md5_out));
        DrawTextW(mem_dc, md_w.as_ptr(), (md_w.len() - 1) as i32, &mut md_r, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);

        // 6. GUID Generator Card
        draw_card_box(mem_dc, hwnd, lay.c_guid, "GUID / UUID v4 Generator", pal.accent, pal, font_title);
        let gy = lay.c_guid.top + s(40);
        let g_gen = RECT { left: lay.c_guid.left + s(12), top: gy, right: lay.c_guid.left + s(106), bottom: gy + s(26) };
        let g_up = RECT { left: g_gen.right + s(6), top: gy, right: g_gen.right + s(6) + s(96), bottom: gy + s(26) };
        let g_br = RECT { left: g_up.right + s(6), top: gy, right: g_up.right + s(6) + s(88), bottom: gy + s(26) };
        let g_cp = RECT { left: lay.c_guid.right - s(76), top: gy, right: lay.c_guid.right - s(12), bottom: gy + s(26) };
        draw_btn(mem_dc, hwnd, g_gen, "Generate", true, st.hovered == Some(HitId::GenGuidBtn), pal, font_sm);
        draw_btn(mem_dc, hwnd, g_up, "Uppercase", st.guid_upper, st.hovered == Some(HitId::ToggleGuidUpper), pal, font_sm);
        draw_btn(mem_dc, hwnd, g_br, "{Braces}", st.guid_braces, st.hovered == Some(HitId::ToggleGuidBraces), pal, font_sm);
        draw_btn(mem_dc, hwnd, g_cp, "Copy", false, st.hovered == Some(HitId::CopyGuidBtn), pal, font_sm);
        st.hits.push(HitRect { rect: g_gen, id: HitId::GenGuidBtn });
        st.hits.push(HitRect { rect: g_up, id: HitId::ToggleGuidUpper });
        st.hits.push(HitRect { rect: g_br, id: HitId::ToggleGuidBraces });
        st.hits.push(HitRect { rect: g_cp, id: HitId::CopyGuidBtn });

        SelectObject(mem_dc, font_title as _);
        SetTextColor(mem_dc, pal.accent2);
        let mut gout = RECT { left: lay.c_guid.left + s(12), top: gy + s(38), right: lay.c_guid.right - s(12), bottom: lay.c_guid.bottom - s(10) };
        let gw = to_wide(&st.guid_out);
        DrawTextW(mem_dc, gw.as_ptr(), (gw.len() - 1) as i32, &mut gout, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);

        // 7. Clipboard Cleaner Card
        draw_card_box(mem_dc, hwnd, lay.c_clip, "Clipboard Cleaner", pal.ok, pal, font_title);
        let cy = lay.c_clip.top + s(40);
        let c_ref = RECT { left: lay.c_clip.left + s(12), top: cy, right: lay.c_clip.left + s(92), bottom: cy + s(26) };
        let c_str = RECT { left: c_ref.right + s(6), top: cy, right: c_ref.right + s(6) + s(148), bottom: cy + s(26) };
        let c_clr = RECT { left: c_str.right + s(6), top: cy, right: c_str.right + s(6) + s(118), bottom: cy + s(26) };
        draw_btn(mem_dc, hwnd, c_ref, "Inspect", false, st.hovered == Some(HitId::RefreshClipBtn), pal, font_sm);
        draw_btn(mem_dc, hwnd, c_str, "Strip to Plain Text", true, st.hovered == Some(HitId::StripClipBtn), pal, font_sm);
        draw_btn(mem_dc, hwnd, c_clr, "Clear Clipboard", false, st.hovered == Some(HitId::ClearClipBtn), pal, font_sm);
        st.hits.push(HitRect { rect: c_ref, id: HitId::RefreshClipBtn });
        st.hits.push(HitRect { rect: c_str, id: HitId::StripClipBtn });
        st.hits.push(HitRect { rect: c_clr, id: HitId::ClearClipBtn });

        SelectObject(mem_dc, font_sm as _);
        SetTextColor(mem_dc, pal.muted);
        let clip_meta = format!("Active formats: {}   |   Plain text length: {} chars", st.clip_formats, st.clip_preview.chars().count());
        let mut cm_r = RECT { left: lay.c_clip.left + s(12), top: cy + s(32), right: lay.c_clip.right - s(12), bottom: cy + s(52) };
        let cmw = to_wide(&clip_meta);
        DrawTextW(mem_dc, cmw.as_ptr(), (cmw.len() - 1) as i32, &mut cm_r, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

        SetTextColor(mem_dc, pal.text);
        let preview = if st.clip_preview.is_empty() {
            "(Clipboard has no Unicode text)".to_string()
        } else {
            st.clip_preview.replace(['\r', '\n'], " ")
        };
        let mut cp_r = RECT { left: lay.c_clip.left + s(12), top: cy + s(54), right: lay.c_clip.right - s(12), bottom: lay.c_clip.bottom - s(10) };
        let cpw = to_wide(&preview);
        DrawTextW(mem_dc, cpw.as_ptr(), (cpw.len() - 1) as i32, &mut cp_r, DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS | DT_NOPREFIX);

        // Top Header (drawn last so scrolled content slides cleanly underneath)
        let hdr_h = s(48);
        let panel_br = CreateSolidBrush(pal.panel);
        FillRect(mem_dc, &RECT { left: 0, top: 0, right: w, bottom: hdr_h }, panel_br);

        SelectObject(mem_dc, font_hdr as _);
        SetTextColor(mem_dc, pal.text);
        let mut hr = RECT { left: s(14), top: s(4), right: w - s(14), bottom: s(28) };
        let hw = to_wide("OmniShell SWAZZ Net & Dev Toolkit");
        DrawTextW(mem_dc, hw.as_ptr(), (hw.len() - 1) as i32, &mut hr, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

        SelectObject(mem_dc, font_sm as _);
        SetTextColor(mem_dc, pal.muted);
        let mut sr = RECT { left: s(14), top: s(26), right: w - s(14), bottom: hdr_h - s(2) };
        let sw_hdr = to_wide("Adapters, TCP Ping, Port Scanner, DNS, SHA-256/MD5 Hasher, GUID & Clipboard Cleaner");
        DrawTextW(mem_dc, sw_hdr.as_ptr(), (sw_hdr.len() - 1) as i32, &mut sr, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

        // Status bar
        let status_h = s(24);
        let st_rc = RECT { left: 0, top: h - status_h, right: w, bottom: h };
        FillRect(mem_dc, &st_rc, panel_br);
        DeleteObject(panel_br as _);

        let bpen = CreatePen(PS_SOLID, 1, pal.border);
        let op = SelectObject(mem_dc, bpen as _);
        MoveToEx(mem_dc, 0, st_rc.top, std::ptr::null_mut());
        LineTo(mem_dc, w, st_rc.top);
        SelectObject(mem_dc, op);
        DeleteObject(bpen as _);

        SelectObject(mem_dc, font_sm as _);
        SetTextColor(mem_dc, pal.muted);
        let mut strc = RECT { left: s(12), top: st_rc.top, right: w - s(12), bottom: st_rc.bottom };
        let stw = to_wide(&st.status);
        DrawTextW(mem_dc, stw.as_ptr(), (stw.len() - 1) as i32, &mut strc, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);

        SetBkMode(mem_dc, old_bk);
        DeleteObject(font_hdr as _);
        DeleteObject(font_title as _);
        DeleteObject(font_reg as _);
        DeleteObject(font_sm as _);
    });

    BitBlt(hdc, 0, 0, w, h, mem_dc, 0, 0, SRCCOPY);
    SelectObject(mem_dc, old_bmp);
    DeleteObject(mem_bmp as _);
    DeleteDC(mem_dc);
    EndPaint(hwnd, &mut ps);
}

fn hit_test(x: i32, y: i32) -> Option<HitId> {
    STATE.with(|c| {
        let b = c.borrow();
        let st = b.as_ref()?;
        st.hits
            .iter()
            .rev()
            .find(|h| x >= h.rect.left && x < h.rect.right && y >= h.rect.top && y < h.rect.bottom)
            .map(|h| h.id)
    })
}

unsafe fn mk_edit(hwnd: HWND, id: usize, init: &str, cue: &str, font: HFONT) -> HWND {
    let hinst = GetModuleHandleW(std::ptr::null());
    let eh = CreateWindowExW(
        0,
        to_wide("EDIT").as_ptr(),
        to_wide(init).as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32,
        0,
        0,
        120,
        24,
        hwnd,
        id as _,
        hinst,
        std::ptr::null(),
    );
    SendMessageW(eh, WM_SETFONT, font as WPARAM, 1);
    SendMessageW(eh, EM_SETCUEBANNER, 1, to_wide(cue).as_ptr() as LPARAM);
    eh
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            let cfg = OmniConfig::load();
            let pal = get_theme(&cfg.theme_id);
            let font = make_font(hwnd, 12, false);
            let ping_host_edit = mk_edit(hwnd, IDC_PING_HOST, "1.1.1.1", "Host / IP", font);
            let ping_port_edit = mk_edit(hwnd, IDC_PING_PORT, "443", "Port", font);
            let scan_host_edit = mk_edit(hwnd, IDC_SCAN_HOST, "127.0.0.1", "Target host", font);
            let scan_ports_edit = mk_edit(hwnd, IDC_SCAN_PORTS, "22,80,135,443,445,3389,8080", "Ports / range", font);
            let dns_host_edit = mk_edit(hwnd, IDC_DNS_HOST, "example.com", "Domain name", font);
            let hash_text_edit = mk_edit(hwnd, IDC_HASH_TEXT, "OmniShell", "Enter text to hash", font);
            let hash_file_edit = mk_edit(hwnd, IDC_HASH_FILE, "", "Select file path...", font);

            let edit_bg_brush = CreateSolidBrush(pal.panel) as isize;
            let (worker_tx, worker_rx) = spawn_worker(hwnd);
            let (sha0, md50) = hash_text("OmniShell");
            let guid0 = generate_guid(false, false);
            let (clip_preview, clip_formats) = inspect_clipboard(hwnd);

            STATE.with(|c| {
                *c.borrow_mut() = Some(SwazzState {
                    theme_id: cfg.theme_id,
                    adapters: Vec::new(),
                    ping_out: "Click Ping 4x to measure TCP connect latency.".into(),
                    scan_out: "Enter host & ports (e.g. 22,80,443 or 80-90) and click Scan.".into(),
                    dns_out: "Enter a hostname and click Lookup.".into(),
                    sha256_out: sha0,
                    md5_out: md50,
                    hash_meta: "Text hash ready".into(),
                    guid_out: guid0,
                    guid_upper: false,
                    guid_braces: false,
                    clip_preview,
                    clip_formats,
                    status: "SWAZZ Net & Dev Toolkit Ready".into(),
                    ping_host_edit,
                    ping_port_edit,
                    scan_host_edit,
                    scan_ports_edit,
                    dns_host_edit,
                    hash_text_edit,
                    hash_file_edit,
                    edit_font: font,
                    edit_bg_brush,
                    scroll_y: 0,
                    hits: Vec::new(),
                    hovered: None,
                    tracking_leave: false,
                    worker_tx,
                    worker_rx,
                });
            });
            layout_edits(hwnd);
            SetTimer(hwnd, TIMER_TRIM, 30_000, None);
            empty_working_set();
            0
        }
        WM_ERASEBKGND => 1,
        WM_SIZE => {
            layout_edits(hwnd);
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_CTLCOLOREDIT => {
            let hdc = wp as windows_sys::Win32::Graphics::Gdi::HDC;
            let (theme_id, brush) = STATE.with(|c| {
                let b = c.borrow();
                let st = b.as_ref().unwrap();
                (st.theme_id.clone(), st.edit_bg_brush)
            });
            let pal = get_theme(&theme_id);
            SetTextColor(hdc, pal.text);
            SetBkColor(hdc, pal.panel);
            brush
        }
        WM_PAINT => {
            paint_window(hwnd);
            0
        }
        WM_APP_WORKER => {
            STATE.with(|c| {
                if let Some(st) = c.borrow_mut().as_mut() {
                    while let Ok(msg) = st.worker_rx.try_recv() {
                        match msg {
                            WorkerMsg::Adapters(a) => {
                                st.status = format!("Detected {} active network adapters", a.len());
                                st.adapters = a;
                            }
                            WorkerMsg::PingResult(s) => {
                                st.ping_out = s;
                                st.status = "Ping complete".into();
                            }
                            WorkerMsg::ScanResult(s) => {
                                st.scan_out = s;
                                st.status = "Port scan complete".into();
                            }
                            WorkerMsg::DnsResult(s) => {
                                st.dns_out = s;
                                st.status = "DNS lookup complete".into();
                            }
                            WorkerMsg::FileHashResult(res) => match res {
                                Ok((sha, md5, bytes)) => {
                                    st.sha256_out = sha;
                                    st.md5_out = md5;
                                    st.hash_meta = format!("File hashed ({bytes} bytes)");
                                    st.status = "File hash complete".into();
                                }
                                Err(e) => {
                                    st.hash_meta = format!("File hash error: {e}");
                                    st.status = "File hash failed".into();
                                }
                            },
                        }
                    }
                }
            });
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_COMMAND => {
            let id = (wp & 0xFFFF) as usize;
            let code = ((wp >> 16) & 0xFFFF) as u32;
            if id == IDC_HASH_TEXT && code == EN_CHANGE {
                let eh = STATE.with(|c| c.borrow().as_ref().map(|s| s.hash_text_edit));
                if let Some(h) = eh {
                    let txt = read_edit(h);
                    let (sha, md5) = hash_text(&txt);
                    STATE.with(|c| {
                        if let Some(st) = c.borrow_mut().as_mut() {
                            st.sha256_out = sha;
                            st.md5_out = md5;
                            st.hash_meta = format!("Text hashed ({} bytes)", txt.len());
                        }
                    });
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
            }
            0
        }
        WM_MOUSEMOVE => {
            let x = (lp & 0xFFFF) as i16 as i32;
            let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
            let hit = hit_test(x, y);
            let mut need_track = false;
            let mut need_paint = false;
            STATE.with(|c| {
                if let Some(st) = c.borrow_mut().as_mut() {
                    if !st.tracking_leave {
                        st.tracking_leave = true;
                        need_track = true;
                    }
                    if st.hovered != hit {
                        st.hovered = hit;
                        need_paint = true;
                    }
                }
            });
            if need_track {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut tme);
            }
            if need_paint {
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            0
        }
        WM_MOUSELEAVE => {
            STATE.with(|c| {
                if let Some(st) = c.borrow_mut().as_mut() {
                    st.hovered = None;
                    st.tracking_leave = false;
                }
            });
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp >> 16) as i16) as i32;
            let step = -(delta / 120) * 32;
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            let cur_s = STATE.with(|c| c.borrow().as_ref().map(|s| s.scroll_y).unwrap_or(0));
            let lay = compute_layout(hwnd, rc.right - rc.left, rc.bottom - rc.top, cur_s);
            STATE.with(|c| {
                if let Some(st) = c.borrow_mut().as_mut() {
                    st.scroll_y = (st.scroll_y + step).clamp(0, lay.max_scroll);
                }
            });
            layout_edits(hwnd);
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_LBUTTONDOWN => {
            SetFocus(hwnd);
            let x = (lp & 0xFFFF) as i16 as i32;
            let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
            let Some(hit) = hit_test(x, y) else {
                return 0;
            };

            let handles = STATE.with(|c| {
                let b = c.borrow();
                let st = b.as_ref().unwrap();
                (
                    st.worker_tx.clone(),
                    st.ping_host_edit,
                    st.ping_port_edit,
                    st.scan_host_edit,
                    st.scan_ports_edit,
                    st.dns_host_edit,
                    st.hash_text_edit,
                    st.hash_file_edit,
                )
            });
            let (tx, ph, pp, sh, sp, dh, ht, hf) = handles;

            match hit {
                HitId::RefreshAdapters => {
                    let _ = tx.send(WorkerCmd::RefreshAdapters);
                }
                HitId::CopyAdapters => {
                    let txt = STATE.with(|c| {
                        let b = c.borrow();
                        let st = b.as_ref().unwrap();
                        st.adapters
                            .iter()
                            .map(|a| format!("{}: {}", a.name, a.addrs.join(", ")))
                            .collect::<Vec<_>>()
                            .join("\r\n")
                    });
                    copy_clipboard(hwnd, &txt);
                    STATE.with(|c| {
                        if let Some(st) = c.borrow_mut().as_mut() {
                            st.status = "Copied adapter IPs".into();
                        }
                    });
                }
                HitId::RunPing => {
                    let host = read_edit(ph);
                    let port: u16 = read_edit(pp).trim().parse().unwrap_or(443);
                    STATE.with(|c| {
                        if let Some(st) = c.borrow_mut().as_mut() {
                            st.ping_out = format!("Pinging {host}:{port}...");
                        }
                    });
                    let _ = tx.send(WorkerCmd::Ping(host, port));
                }
                HitId::RunScan => {
                    let host = read_edit(sh);
                    let spec = read_edit(sp);
                    STATE.with(|c| {
                        if let Some(st) = c.borrow_mut().as_mut() {
                            st.scan_out = format!("Scanning {host}...");
                        }
                    });
                    let _ = tx.send(WorkerCmd::Scan(host, spec));
                }
                HitId::RunDns => {
                    let host = read_edit(dh);
                    STATE.with(|c| {
                        if let Some(st) = c.borrow_mut().as_mut() {
                            st.dns_out = format!("Resolving {host}...");
                        }
                    });
                    let _ = tx.send(WorkerCmd::Dns(host));
                }
                HitId::CopyDns => {
                    let txt = STATE.with(|c| c.borrow().as_ref().unwrap().dns_out.clone());
                    copy_clipboard(hwnd, &txt);
                }
                HitId::HashTextBtn => {
                    let txt = read_edit(ht);
                    let (sha, md5) = hash_text(&txt);
                    STATE.with(|c| {
                        if let Some(st) = c.borrow_mut().as_mut() {
                            st.sha256_out = sha;
                            st.md5_out = md5;
                            st.hash_meta = format!("Text hashed ({} bytes)", txt.len());
                        }
                    });
                }
                HitId::BrowseFileBtn => {
                    let mut buf = [0u16; 520];
                    let filter: Vec<u16> = "All Files (*.*)\0*.*\0\0".encode_utf16().collect();
                    let mut ofn: OPENFILENAMEW = std::mem::zeroed();
                    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
                    ofn.hwndOwner = hwnd;
                    ofn.lpstrFilter = filter.as_ptr();
                    ofn.lpstrFile = buf.as_mut_ptr();
                    ofn.nMaxFile = buf.len() as u32;
                    ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST;
                    if GetOpenFileNameW(&mut ofn) != 0 {
                        let end = buf.iter().position(|&c| c == 0).unwrap_or(0);
                        let p = String::from_utf16_lossy(&buf[..end]);
                        SetWindowTextW(hf, to_wide(&p).as_ptr());
                        let _ = tx.send(WorkerCmd::HashFile(p));
                    }
                }
                HitId::HashFileBtn => {
                    let p = read_edit(hf);
                    if !p.trim().is_empty() {
                        STATE.with(|c| {
                            if let Some(st) = c.borrow_mut().as_mut() {
                                st.hash_meta = "Hashing file...".into();
                            }
                        });
                        let _ = tx.send(WorkerCmd::HashFile(p));
                    }
                }
                HitId::CopyShaBtn => {
                    let txt = STATE.with(|c| c.borrow().as_ref().unwrap().sha256_out.clone());
                    copy_clipboard(hwnd, &txt);
                    STATE.with(|c| {
                        if let Some(st) = c.borrow_mut().as_mut() {
                            st.status = "Copied SHA-256".into();
                        }
                    });
                }
                HitId::CopyMd5Btn => {
                    let txt = STATE.with(|c| c.borrow().as_ref().unwrap().md5_out.clone());
                    copy_clipboard(hwnd, &txt);
                    STATE.with(|c| {
                        if let Some(st) = c.borrow_mut().as_mut() {
                            st.status = "Copied MD5".into();
                        }
                    });
                }
                HitId::GenGuidBtn => {
                    STATE.with(|c| {
                        if let Some(st) = c.borrow_mut().as_mut() {
                            st.guid_out = generate_guid(st.guid_upper, st.guid_braces);
                        }
                    });
                }
                HitId::ToggleGuidUpper => {
                    STATE.with(|c| {
                        if let Some(st) = c.borrow_mut().as_mut() {
                            st.guid_upper = !st.guid_upper;
                            st.guid_out = if st.guid_upper {
                                st.guid_out.to_ascii_uppercase()
                            } else {
                                st.guid_out.to_ascii_lowercase()
                            };
                        }
                    });
                }
                HitId::ToggleGuidBraces => {
                    STATE.with(|c| {
                        if let Some(st) = c.borrow_mut().as_mut() {
                            st.guid_braces = !st.guid_braces;
                            let core = st.guid_out.trim_matches(|ch| ch == '{' || ch == '}').to_string();
                            st.guid_out = if st.guid_braces {
                                format!("{{{core}}}")
                            } else {
                                core
                            };
                        }
                    });
                }
                HitId::CopyGuidBtn => {
                    let txt = STATE.with(|c| c.borrow().as_ref().unwrap().guid_out.clone());
                    copy_clipboard(hwnd, &txt);
                    STATE.with(|c| {
                        if let Some(st) = c.borrow_mut().as_mut() {
                            st.status = "Copied GUID".into();
                        }
                    });
                }
                HitId::RefreshClipBtn => {
                    let (prev, cnt) = inspect_clipboard(hwnd);
                    STATE.with(|c| {
                        if let Some(st) = c.borrow_mut().as_mut() {
                            st.clip_preview = prev;
                            st.clip_formats = cnt;
                            st.status = "Inspected clipboard".into();
                        }
                    });
                }
                HitId::StripClipBtn => {
                    let (prev, _) = inspect_clipboard(hwnd);
                    if !prev.is_empty() {
                        copy_clipboard(hwnd, &prev);
                    }
                    let (prev2, cnt2) = inspect_clipboard(hwnd);
                    STATE.with(|c| {
                        if let Some(st) = c.borrow_mut().as_mut() {
                            st.clip_preview = prev2;
                            st.clip_formats = cnt2;
                            st.status = "Stripped clipboard to plain text".into();
                        }
                    });
                }
                HitId::ClearClipBtn => {
                    if OpenClipboard(hwnd) != 0 {
                        EmptyClipboard();
                        CloseClipboard();
                    }
                    let (prev, cnt) = inspect_clipboard(hwnd);
                    STATE.with(|c| {
                        if let Some(st) = c.borrow_mut().as_mut() {
                            st.clip_preview = prev;
                            st.clip_formats = cnt;
                            st.status = "Cleared clipboard".into();
                        }
                    });
                }
            }
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_TIMER => {
            if wp == TIMER_TRIM {
                empty_working_set();
            }
            0
        }
        WM_DESTROY => {
            STATE.with(|c| {
                if let Some(st) = c.borrow_mut().take() {
                    let _ = st.worker_tx.send(WorkerCmd::Quit);
                    if st.edit_bg_brush != 0 {
                        DeleteObject(st.edit_bg_brush as _);
                    }
                    if !st.edit_font.is_null() {
                        DeleteObject(st.edit_font as _);
                    }
                }
            });
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sha256_and_md5_vectors() {
        let (sha_empty, md5_empty) = hash_text("");
        assert_eq!(
            sha_empty,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(md5_empty, "d41d8cd98f00b204e9800998ecf8427e");

        let (_, md5_abc) = hash_text("abc");
        assert_eq!(md5_abc, "900150983cd24fb0d6963f7d28e17f72");
    }

    #[test]
    fn test_guid_generation_and_formatting() {
        let g1 = generate_guid(false, false);
        assert_eq!(g1.len(), 36);
        assert_eq!(&g1[14..15], "4");
        let g2 = generate_guid(true, true);
        assert!(g2.starts_with('{') && g2.ends_with('}'));
        assert_eq!(g2, g2.to_ascii_uppercase());
    }

    #[test]
    fn test_parse_ports_spec() {
        let ports = parse_ports_spec("443, 80, 80-82").unwrap();
        assert_eq!(ports, vec![80, 81, 82, 443]);
        assert!(parse_ports_spec("0").is_err());
        assert!(parse_ports_spec("100-50").is_err());
    }
}
