#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use omnishell_core::calc::eval_expr;
use omnishell_core::config::OmniConfig;
use omnishell_core::panic::is_test_mode;
use omnishell_ui::{
    clamp_to_monitor, dpi_scale, empty_working_set, get_theme, init_win32_app, to_wide,
    ThemePalette,
};
use std::cell::RefCell;
use windows_sys::Win32::Foundation::{GlobalFree, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, InvalidateRect,
    RoundRect, SelectObject, SetBkColor, SetBkMode, SetTextColor, CLEARTYPE_QUALITY,
    CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT,
    DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, FF_SWISS, FW_BOLD, FW_NORMAL, HFONT,
    OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT,
};
use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_BACK, VK_CONTROL,
    VK_ESCAPE, VK_RETURN,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect, GetMessageW,
    GetWindowTextW, LoadCursorW, MoveWindow, PostQuitMessage, RegisterClassW, SendMessageW,
    SetTimer, ShowWindow, TranslateMessage, EN_CHANGE, ES_AUTOHSCROLL, IDC_ARROW,
    MSG, SW_HIDE, SW_SHOW, WM_CHAR, WM_COMMAND, WM_CREATE, WM_CTLCOLOREDIT, WM_DESTROY,
    WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SETFONT,
    WM_SIZE, WM_TIMER, WNDCLASSW, WS_BORDER, WS_CHILD, WS_OVERLAPPEDWINDOW, WS_TABSTOP, WS_VISIBLE,
};

const APP_CLASS: &str = "OmniShellCalcCls";
const WM_MOUSELEAVE: u32 = 0x02A3;
const TIMER_TRIM: usize = 1;
const IDC_UNIT_EDIT: usize = 4301;
const CF_UNICODETEXT: u32 = 13;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalcMode {
    Standard,
    Scientific,
    Programmer,
    Converter,
}

impl CalcMode {
    pub fn label(self) -> &'static str {
        match self {
            CalcMode::Standard => "Standard",
            CalcMode::Scientific => "Scientific",
            CalcMode::Programmer => "Programmer",
            CalcMode::Converter => "Converter",
        }
    }
}

#[derive(Debug, Clone)]
pub struct CalcResult {
    pub display: String,
    pub value: f64,
    pub int_val: Option<i64>,
}

pub fn format_float(v: f64) -> String {
    if !v.is_finite() {
        return "Error".into();
    }
    if v.fract() == 0.0 && v.abs() < 1e15 {
        return format!("{}", v as i64);
    }
    let s = format!("{v:.12}");
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "-0" {
        "0".into()
    } else {
        trimmed.to_string()
    }
}

pub fn format_programmer_bases(val: i64) -> (String, String, String, String) {
    let bits = val as u64;
    let hex = format!("{bits:X}");
    let dec = val.to_string();
    let oct = format!("{bits:o}");
    let bin = if bits == 0 {
        "0".to_string()
    } else {
        let raw = format!("{bits:b}");
        let pad = (4 - (raw.len() % 4)) % 4;
        let padded = format!("{}{raw}", "0".repeat(pad));
        padded
            .as_bytes()
            .chunks(4)
            .map(|c| std::str::from_utf8(c).unwrap_or(""))
            .collect::<Vec<_>>()
            .join(" ")
    };
    (hex, dec, oct, bin)
}

#[derive(Debug, Clone, PartialEq)]
enum PTok {
    Num(f64, Option<i64>),
    Ident(String),
    Op(String),
    LParen,
    RParen,
}

fn tokenize_calc(input: &str) -> Result<Vec<PTok>, String> {
    let s = input
        .replace('×', "*")
        .replace('÷', "/")
        .replace('−', "-")
        .replace('π', "pi");
    let chars: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;

    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c == '0' && i + 1 < chars.len() && matches!(chars[i + 1], 'x' | 'X' | 'b' | 'B' | 'o' | 'O')
        {
            let radix = match chars[i + 1] {
                'x' | 'X' => 16,
                'b' | 'B' => 2,
                _ => 8,
            };
            i += 2;
            let start = i;
            while i < chars.len() && chars[i].is_digit(radix) {
                i += 1;
            }
            if i == start {
                return Err("Invalid base literal".into());
            }
            let digits: String = chars[start..i].iter().collect();
            let u = u64::from_str_radix(&digits, radix).map_err(|_| "Overflow".to_string())?;
            let iv = u as i64;
            out.push(PTok::Num(iv as f64, Some(iv)));
            continue;
        }
        if c.is_ascii_digit() || c == '.' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            if i < chars.len() && (chars[i] == 'e' || chars[i] == 'E') {
                let save = i;
                i += 1;
                if i < chars.len() && (chars[i] == '+' || chars[i] == '-') {
                    i += 1;
                }
                if i < chars.len() && chars[i].is_ascii_digit() {
                    while i < chars.len() && chars[i].is_ascii_digit() {
                        i += 1;
                    }
                } else {
                    i = save;
                }
            }
            let raw: String = chars[start..i].iter().collect();
            let iv = raw.parse::<i64>().ok();
            let fv: f64 = raw.parse().map_err(|_| "Invalid number".to_string())?;
            out.push(PTok::Num(fv, iv));
            continue;
        }
        if c.is_ascii_alphabetic() {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect::<String>().to_ascii_lowercase();
            match word.as_str() {
                "and" | "or" | "xor" | "mod" | "not" => out.push(PTok::Op(word)),
                "pi" => out.push(PTok::Num(std::f64::consts::PI, None)),
                "e" => out.push(PTok::Num(std::f64::consts::E, None)),
                _ => out.push(PTok::Ident(word)),
            }
            continue;
        }
        if c == '<' && chars.get(i + 1) == Some(&'<') {
            out.push(PTok::Op("<<".into()));
            i += 2;
            continue;
        }
        if c == '>' && chars.get(i + 1) == Some(&'>') {
            out.push(PTok::Op(">>".into()));
            i += 2;
            continue;
        }
        match c {
            '+' | '-' | '*' | '/' | '%' | '^' | '&' | '|' | '~' | '!' => {
                out.push(PTok::Op(c.to_string()));
            }
            '(' => out.push(PTok::LParen),
            ')' => out.push(PTok::RParen),
            _ => return Err(format!("Unexpected '{c}'")),
        }
        i += 1;
    }
    Ok(out)
}

#[derive(Clone, Copy)]
struct Val {
    f: f64,
    i: Option<i64>,
}

impl Val {
    fn from_f(f: f64) -> Self {
        let i = if f.is_finite() && f.fract() == 0.0 && f >= i64::MIN as f64 && f <= i64::MAX as f64 {
            Some(f as i64)
        } else {
            None
        };
        Self { f, i }
    }
    fn from_i(i: i64) -> Self {
        Self { f: i as f64, i: Some(i) }
    }
    fn as_i64(self) -> Result<i64, String> {
        self.i.ok_or_else(|| "Integer required".to_string())
    }
}

struct Parser<'a> {
    toks: &'a [PTok],
    pos: usize,
    deg: bool,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&PTok> {
        self.toks.get(self.pos)
    }

    fn parse_bitwise_or(&mut self) -> Result<Val, String> {
        let mut lhs = self.parse_bitwise_xor()?;
        while let Some(PTok::Op(op)) = self.peek() {
            if op == "|" || op == "or" {
                self.pos += 1;
                let rhs = self.parse_bitwise_xor()?;
                lhs = Val::from_i(lhs.as_i64()? | rhs.as_i64()?);
            } else {
                break;
            }
        }
        Ok(lhs)
    }

    fn parse_bitwise_xor(&mut self) -> Result<Val, String> {
        let mut lhs = self.parse_bitwise_and()?;
        while let Some(PTok::Op(op)) = self.peek() {
            if op == "xor" {
                self.pos += 1;
                let rhs = self.parse_bitwise_and()?;
                lhs = Val::from_i(lhs.as_i64()? ^ rhs.as_i64()?);
            } else {
                break;
            }
        }
        Ok(lhs)
    }

    fn parse_bitwise_and(&mut self) -> Result<Val, String> {
        let mut lhs = self.parse_shift()?;
        while let Some(PTok::Op(op)) = self.peek() {
            if op == "&" || op == "and" {
                self.pos += 1;
                let rhs = self.parse_shift()?;
                lhs = Val::from_i(lhs.as_i64()? & rhs.as_i64()?);
            } else {
                break;
            }
        }
        Ok(lhs)
    }

    fn parse_shift(&mut self) -> Result<Val, String> {
        let mut lhs = self.parse_add()?;
        while let Some(PTok::Op(op)) = self.peek() {
            if op == "<<" || op == ">>" {
                let sh = op.clone();
                self.pos += 1;
                let rhs = self.parse_add()?.as_i64()?;
                let lv = lhs.as_i64()?;
                if !(0..64).contains(&rhs) {
                    return Err("Shift out of range".into());
                }
                lhs = Val::from_i(if sh == "<<" {
                    lv.wrapping_shl(rhs as u32)
                } else {
                    lv.wrapping_shr(rhs as u32)
                });
            } else {
                break;
            }
        }
        Ok(lhs)
    }

    fn parse_add(&mut self) -> Result<Val, String> {
        let mut lhs = self.parse_mul()?;
        while let Some(PTok::Op(op)) = self.peek() {
            match op.as_str() {
                "+" => {
                    self.pos += 1;
                    let rhs = self.parse_mul()?;
                    lhs = match (lhs.i, rhs.i) {
                        (Some(a), Some(b)) => a
                            .checked_add(b)
                            .map(Val::from_i)
                            .unwrap_or_else(|| Val::from_f(lhs.f + rhs.f)),
                        _ => Val::from_f(lhs.f + rhs.f),
                    };
                }
                "-" => {
                    self.pos += 1;
                    let rhs = self.parse_mul()?;
                    lhs = match (lhs.i, rhs.i) {
                        (Some(a), Some(b)) => a
                            .checked_sub(b)
                            .map(Val::from_i)
                            .unwrap_or_else(|| Val::from_f(lhs.f - rhs.f)),
                        _ => Val::from_f(lhs.f - rhs.f),
                    };
                }
                _ => break,
            }
        }
        Ok(lhs)
    }

    fn parse_mul(&mut self) -> Result<Val, String> {
        let mut lhs = self.parse_pow()?;
        while let Some(PTok::Op(op)) = self.peek() {
            match op.as_str() {
                "*" => {
                    self.pos += 1;
                    let rhs = self.parse_pow()?;
                    lhs = match (lhs.i, rhs.i) {
                        (Some(a), Some(b)) => a
                            .checked_mul(b)
                            .map(Val::from_i)
                            .unwrap_or_else(|| Val::from_f(lhs.f * rhs.f)),
                        _ => Val::from_f(lhs.f * rhs.f),
                    };
                }
                "/" => {
                    self.pos += 1;
                    let rhs = self.parse_pow()?;
                    if rhs.f == 0.0 {
                        return Err("Division by zero".into());
                    }
                    lhs = match (lhs.i, rhs.i) {
                        (Some(a), Some(b)) if b != 0 && a % b == 0 => Val::from_i(a / b),
                        _ => Val::from_f(lhs.f / rhs.f),
                    };
                }
                "%" | "mod" => {
                    self.pos += 1;
                    let rhs = self.parse_pow()?;
                    if rhs.f == 0.0 {
                        return Err("Modulo by zero".into());
                    }
                    lhs = match (lhs.i, rhs.i) {
                        (Some(a), Some(b)) if b != 0 => Val::from_i(a.wrapping_rem(b)),
                        _ => Val::from_f(lhs.f % rhs.f),
                    };
                }
                _ => break,
            }
        }
        Ok(lhs)
    }

    fn parse_pow(&mut self) -> Result<Val, String> {
        let base = self.parse_unary()?;
        if let Some(PTok::Op(op)) = self.peek() {
            if op == "^" {
                self.pos += 1;
                let exp = self.parse_pow()?;
                return Ok(Val::from_f(base.f.powf(exp.f)));
            }
        }
        Ok(base)
    }

    fn parse_unary(&mut self) -> Result<Val, String> {
        if let Some(PTok::Op(op)) = self.peek() {
            match op.as_str() {
                "-" => {
                    self.pos += 1;
                    let v = self.parse_unary()?;
                    return Ok(v
                        .i
                        .and_then(i64::checked_neg)
                        .map(Val::from_i)
                        .unwrap_or_else(|| Val::from_f(-v.f)));
                }
                "+" => {
                    self.pos += 1;
                    return self.parse_unary();
                }
                "~" | "not" => {
                    self.pos += 1;
                    let v = self.parse_unary()?;
                    return Ok(Val::from_i(!v.as_i64()?));
                }
                _ => {}
            }
        }
        self.parse_postfix()
    }

    fn parse_postfix(&mut self) -> Result<Val, String> {
        let mut v = self.parse_primary()?;
        while let Some(PTok::Op(op)) = self.peek() {
            if op == "!" {
                self.pos += 1;
                let n = v.as_i64().map_err(|_| "Factorial needs integer".to_string())?;
                if !(0..=20).contains(&n) {
                    return Err("Factorial range 0..20".into());
                }
                let mut acc = 1i64;
                for k in 2..=n {
                    acc *= k;
                }
                v = Val::from_i(acc);
            } else {
                break;
            }
        }
        Ok(v)
    }

    fn parse_primary(&mut self) -> Result<Val, String> {
        let tok = self.toks.get(self.pos).cloned().ok_or("Unexpected end")?;
        match tok {
            PTok::Num(f, i) => {
                self.pos += 1;
                Ok(Val { f, i })
            }
            PTok::LParen => {
                self.pos += 1;
                let v = self.parse_bitwise_or()?;
                if self.peek() != Some(&PTok::RParen) {
                    return Err("Missing ')'".into());
                }
                self.pos += 1;
                Ok(v)
            }
            PTok::Ident(name) => {
                self.pos += 1;
                if self.peek() != Some(&PTok::LParen) {
                    return Err(format!("Unknown symbol '{name}'"));
                }
                self.pos += 1;
                let arg = self.parse_bitwise_or()?;
                if self.peek() != Some(&PTok::RParen) {
                    return Err("Missing ')'".into());
                }
                self.pos += 1;
                let rad = |x: f64| if self.deg { x.to_radians() } else { x };
                let out_ang = |r: f64| if self.deg { r.to_degrees() } else { r };
                let res = match name.as_str() {
                    "sin" => rad(arg.f).sin(),
                    "cos" => rad(arg.f).cos(),
                    "tan" => rad(arg.f).tan(),
                    "asin" => out_ang(arg.f.asin()),
                    "acos" => out_ang(arg.f.acos()),
                    "atan" => out_ang(arg.f.atan()),
                    "sqrt" => {
                        if arg.f < 0.0 {
                            return Err("Sqrt of negative".into());
                        }
                        arg.f.sqrt()
                    }
                    "ln" => {
                        if arg.f <= 0.0 {
                            return Err("ln domain error".into());
                        }
                        arg.f.ln()
                    }
                    "log" => {
                        if arg.f <= 0.0 {
                            return Err("log domain error".into());
                        }
                        arg.f.log10()
                    }
                    "exp" => arg.f.exp(),
                    "abs" => arg.f.abs(),
                    "floor" => arg.f.floor(),
                    "ceil" => arg.f.ceil(),
                    _ => return Err(format!("Unknown fn '{name}'")),
                };
                if !res.is_finite() {
                    return Err("Math domain error".into());
                }
                Ok(Val::from_f(res))
            }
            _ => Err("Expected number or '('".into()),
        }
    }
}

pub fn eval_calc_expr(input: &str, mode: CalcMode, deg: bool) -> Result<CalcResult, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("Empty expression".into());
    }

    // Exercise omnishell_core::calc::eval_expr directly for basic Standard expressions.
    if mode == CalcMode::Standard
        && trimmed
            .chars()
            .all(|c| c.is_ascii_digit() || " .+-*/%^()".contains(c))
    {
        let v = eval_expr(trimmed)?;
        if !v.is_finite() {
            return Err("Overflow".into());
        }
        let int_val = if v.fract() == 0.0 && v >= i64::MIN as f64 && v <= i64::MAX as f64 {
            Some(v as i64)
        } else {
            None
        };
        return Ok(CalcResult {
            display: format_float(v),
            value: v,
            int_val,
        });
    }

    let toks = tokenize_calc(trimmed)?;
    if toks.is_empty() {
        return Err("Empty expression".into());
    }
    let mut p = Parser {
        toks: &toks,
        pos: 0,
        deg,
    };
    let val = p.parse_bitwise_or()?;
    if p.pos != toks.len() {
        return Err("Unexpected trailing token".into());
    }
    if !val.f.is_finite() {
        return Err("Overflow".into());
    }
    let display = match (mode, val.i) {
        (CalcMode::Programmer, Some(iv)) => format!("{iv}"),
        _ => format_float(val.f),
    };
    Ok(CalcResult {
        display,
        value: val.f,
        int_val: val.i,
    })
}

#[derive(Debug, Clone, Copy)]
pub struct UnitCat {
    pub name: &'static str,
    pub units: &'static [(&'static str, f64)],
}

pub const UNIT_CATEGORIES: &[UnitCat] = &[
    UnitCat {
        name: "Length",
        units: &[
            ("mm", 0.001),
            ("cm", 0.01),
            ("m", 1.0),
            ("km", 1000.0),
            ("in", 0.0254),
            ("ft", 0.3048),
            ("yd", 0.9144),
            ("mi", 1609.344),
        ],
    },
    UnitCat {
        name: "Mass",
        units: &[
            ("mg", 0.000001),
            ("g", 0.001),
            ("kg", 1.0),
            ("oz", 0.028349523125),
            ("lb", 0.45359237),
        ],
    },
    UnitCat {
        name: "Temp",
        units: &[("°C", 1.0), ("°F", 1.0), ("K", 1.0)],
    },
    UnitCat {
        name: "Data",
        units: &[
            ("B", 1.0),
            ("KB", 1000.0),
            ("MB", 1e6),
            ("GB", 1e9),
            ("TB", 1e12),
            ("KiB", 1024.0),
            ("MiB", 1048576.0),
            ("GiB", 1073741824.0),
        ],
    },
    UnitCat {
        name: "Speed",
        units: &[
            ("m/s", 1.0),
            ("km/h", 1.0 / 3.6),
            ("mph", 0.44704),
            ("kn", 0.514444),
        ],
    },
    UnitCat {
        name: "Time",
        units: &[
            ("ms", 0.001),
            ("s", 1.0),
            ("min", 60.0),
            ("h", 3600.0),
            ("d", 86400.0),
            ("wk", 604800.0),
        ],
    },
];

pub fn convert_unit(cat_idx: usize, from_idx: usize, to_idx: usize, val: f64) -> Option<f64> {
    let cat = UNIT_CATEGORIES.get(cat_idx)?;
    let from = cat.units.get(from_idx)?;
    let to = cat.units.get(to_idx)?;
    if cat.name == "Temp" {
        let c = match from.0 {
            "°C" => val,
            "°F" => (val - 32.0) * 5.0 / 9.0,
            "K" => val - 273.15,
            _ => return None,
        };
        let out = match to.0 {
            "°C" => c,
            "°F" => c * 9.0 / 5.0 + 32.0,
            "K" => c + 273.15,
            _ => return None,
        };
        return Some(out);
    }
    Some(val * from.1 / to.1)
}

#[derive(Clone)]
struct HistoryItem {
    expr: String,
    result: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HitId {
    Mode(CalcMode),
    DegRad,
    Key(usize),
    CopyResult,
    ClearHistory,
    HistoryRow(usize),
    UnitCat(usize),
    UnitFrom(usize),
    UnitTo(usize),
    UnitSwap,
}

struct HitRect {
    rect: RECT,
    id: HitId,
}

struct KeySpec {
    label: &'static str,
    insert: &'static str,
    accent: bool,
    danger: bool,
}

const STD_KEYS: &[KeySpec] = &[
    KeySpec { label: "MC", insert: "@MC", accent: false, danger: false },
    KeySpec { label: "MR", insert: "@MR", accent: false, danger: false },
    KeySpec { label: "M+", insert: "@M+", accent: false, danger: false },
    KeySpec { label: "M-", insert: "@M-", accent: false, danger: false },
    KeySpec { label: "%", insert: "%", accent: false, danger: false },
    KeySpec { label: "CE", insert: "@CE", accent: false, danger: true },
    KeySpec { label: "C", insert: "@C", accent: false, danger: true },
    KeySpec { label: "⌫", insert: "@BS", accent: false, danger: false },
    KeySpec { label: "1/x", insert: "@INV", accent: false, danger: false },
    KeySpec { label: "x²", insert: "^2", accent: false, danger: false },
    KeySpec { label: "√x", insert: "sqrt(", accent: false, danger: false },
    KeySpec { label: "÷", insert: "/", accent: false, danger: false },
    KeySpec { label: "7", insert: "7", accent: false, danger: false },
    KeySpec { label: "8", insert: "8", accent: false, danger: false },
    KeySpec { label: "9", insert: "9", accent: false, danger: false },
    KeySpec { label: "×", insert: "*", accent: false, danger: false },
    KeySpec { label: "4", insert: "4", accent: false, danger: false },
    KeySpec { label: "5", insert: "5", accent: false, danger: false },
    KeySpec { label: "6", insert: "6", accent: false, danger: false },
    KeySpec { label: "−", insert: "-", accent: false, danger: false },
    KeySpec { label: "1", insert: "1", accent: false, danger: false },
    KeySpec { label: "2", insert: "2", accent: false, danger: false },
    KeySpec { label: "3", insert: "3", accent: false, danger: false },
    KeySpec { label: "+", insert: "+", accent: false, danger: false },
    KeySpec { label: "±", insert: "@NEG", accent: false, danger: false },
    KeySpec { label: "0", insert: "0", accent: false, danger: false },
    KeySpec { label: ".", insert: ".", accent: false, danger: false },
    KeySpec { label: "=", insert: "@EQ", accent: true, danger: false },
];

const SCI_KEYS: &[KeySpec] = &[
    KeySpec { label: "sin", insert: "sin(", accent: false, danger: false },
    KeySpec { label: "cos", insert: "cos(", accent: false, danger: false },
    KeySpec { label: "tan", insert: "tan(", accent: false, danger: false },
    KeySpec { label: "π", insert: "pi", accent: false, danger: false },
    KeySpec { label: "e", insert: "e", accent: false, danger: false },
    KeySpec { label: "ln", insert: "ln(", accent: false, danger: false },
    KeySpec { label: "log", insert: "log(", accent: false, danger: false },
    KeySpec { label: "eˣ", insert: "exp(", accent: false, danger: false },
    KeySpec { label: "(", insert: "(", accent: false, danger: false },
    KeySpec { label: ")", insert: ")", accent: false, danger: false },
    KeySpec { label: "xʸ", insert: "^", accent: false, danger: false },
    KeySpec { label: "7", insert: "7", accent: false, danger: false },
    KeySpec { label: "8", insert: "8", accent: false, danger: false },
    KeySpec { label: "9", insert: "9", accent: false, danger: false },
    KeySpec { label: "÷", insert: "/", accent: false, danger: false },
    KeySpec { label: "√", insert: "sqrt(", accent: false, danger: false },
    KeySpec { label: "4", insert: "4", accent: false, danger: false },
    KeySpec { label: "5", insert: "5", accent: false, danger: false },
    KeySpec { label: "6", insert: "6", accent: false, danger: false },
    KeySpec { label: "×", insert: "*", accent: false, danger: false },
    KeySpec { label: "n!", insert: "!", accent: false, danger: false },
    KeySpec { label: "1", insert: "1", accent: false, danger: false },
    KeySpec { label: "2", insert: "2", accent: false, danger: false },
    KeySpec { label: "3", insert: "3", accent: false, danger: false },
    KeySpec { label: "−", insert: "-", accent: false, danger: false },
    KeySpec { label: "|x|", insert: "abs(", accent: false, danger: false },
    KeySpec { label: "0", insert: "0", accent: false, danger: false },
    KeySpec { label: ".", insert: ".", accent: false, danger: false },
    KeySpec { label: "+", insert: "+", accent: false, danger: false },
    KeySpec { label: "=", insert: "@EQ", accent: true, danger: false },
    KeySpec { label: "C", insert: "@C", accent: false, danger: true },
    KeySpec { label: "⌫", insert: "@BS", accent: false, danger: false },
    KeySpec { label: "asin", insert: "asin(", accent: false, danger: false },
    KeySpec { label: "acos", insert: "acos(", accent: false, danger: false },
    KeySpec { label: "atan", insert: "atan(", accent: false, danger: false },
];

const PROG_KEYS: &[KeySpec] = &[
    KeySpec { label: "A", insert: "A", accent: false, danger: false },
    KeySpec { label: "B", insert: "B", accent: false, danger: false },
    KeySpec { label: "C", insert: "C", accent: false, danger: false },
    KeySpec { label: "D", insert: "D", accent: false, danger: false },
    KeySpec { label: "CLR", insert: "@C", accent: false, danger: true },
    KeySpec { label: "E", insert: "E", accent: false, danger: false },
    KeySpec { label: "F", insert: "F", accent: false, danger: false },
    KeySpec { label: "0x", insert: "0x", accent: false, danger: false },
    KeySpec { label: "0b", insert: "0b", accent: false, danger: false },
    KeySpec { label: "⌫", insert: "@BS", accent: false, danger: false },
    KeySpec { label: "AND", insert: " and ", accent: false, danger: false },
    KeySpec { label: "OR", insert: " or ", accent: false, danger: false },
    KeySpec { label: "XOR", insert: " xor ", accent: false, danger: false },
    KeySpec { label: "NOT", insert: "~", accent: false, danger: false },
    KeySpec { label: "÷", insert: "/", accent: false, danger: false },
    KeySpec { label: "<<", insert: "<<", accent: false, danger: false },
    KeySpec { label: "7", insert: "7", accent: false, danger: false },
    KeySpec { label: "8", insert: "8", accent: false, danger: false },
    KeySpec { label: "9", insert: "9", accent: false, danger: false },
    KeySpec { label: "×", insert: "*", accent: false, danger: false },
    KeySpec { label: ">>", insert: ">>", accent: false, danger: false },
    KeySpec { label: "4", insert: "4", accent: false, danger: false },
    KeySpec { label: "5", insert: "5", accent: false, danger: false },
    KeySpec { label: "6", insert: "6", accent: false, danger: false },
    KeySpec { label: "−", insert: "-", accent: false, danger: false },
    KeySpec { label: "mod", insert: " mod ", accent: false, danger: false },
    KeySpec { label: "1", insert: "1", accent: false, danger: false },
    KeySpec { label: "2", insert: "2", accent: false, danger: false },
    KeySpec { label: "3", insert: "3", accent: false, danger: false },
    KeySpec { label: "+", insert: "+", accent: false, danger: false },
    KeySpec { label: "(", insert: "(", accent: false, danger: false },
    KeySpec { label: ")", insert: ")", accent: false, danger: false },
    KeySpec { label: "0", insert: "0", accent: false, danger: false },
    KeySpec { label: "±", insert: "@NEG", accent: false, danger: false },
    KeySpec { label: "=", insert: "@EQ", accent: true, danger: false },
];

struct CalcState {
    theme_id: String,
    mode: CalcMode,
    deg: bool,
    expr: String,
    result: String,
    last_int: Option<i64>,
    memory: f64,
    just_evaluated: bool,
    history: Vec<HistoryItem>,
    history_scroll: usize,

    unit_cat: usize,
    unit_from: usize,
    unit_to: usize,
    unit_input: String,
    unit_edit: HWND,
    edit_font: HFONT,
    edit_bg_brush: isize,

    hits: Vec<HitRect>,
    hovered: Option<HitId>,
    tracking_leave: bool,
}

thread_local! {
    static STATE: RefCell<Option<CalcState>> = const { RefCell::new(None) };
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

        let w = dpi_scale(std::ptr::null_mut(), 760);
        let h = dpi_scale(std::ptr::null_mut(), 560);
        let rc = clamp_to_monitor(RECT {
            left: 160,
            top: 100,
            right: 160 + w,
            bottom: 100 + h,
        });

        let hwnd = CreateWindowExW(
            0,
            cls.as_ptr(),
            to_wide("OmniShell Calculator").as_ptr(),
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

unsafe fn copy_text_to_clipboard(hwnd: HWND, text: &str) {
    let wide = to_wide(text);
    let bytes = wide.len() * 2;
    let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes);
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

unsafe fn layout_unit_edit(hwnd: HWND) {
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    let s = |px: i32| dpi_scale(hwnd, px);
    let w = (rc.right - rc.left).max(300);
    let left_w = (w * 63 / 100).max(s(320));
    let info = STATE.with(|c| {
        c.borrow()
            .as_ref()
            .map(|st| (st.unit_edit, st.mode == CalcMode::Converter))
    });
    if let Some((eh, show)) = info {
        ShowWindow(eh, if show { SW_SHOW } else { SW_HIDE });
        if show {
            MoveWindow(eh, s(24), s(162), left_w - s(48), s(30), 1);
        }
    }
}

fn evaluate_current(st: &mut CalcState) {
    let src = if st.expr.trim().is_empty() {
        "0"
    } else {
        st.expr.as_str()
    };
    match eval_calc_expr(src, st.mode, st.deg) {
        Ok(res) => {
            if !st.expr.trim().is_empty() {
                st.history.insert(
                    0,
                    HistoryItem {
                        expr: st.expr.clone(),
                        result: res.display.clone(),
                    },
                );
                if st.history.len() > 64 {
                    st.history.pop();
                }
            }
            st.result = res.display;
            st.last_int = res.int_val;
            st.just_evaluated = true;
        }
        Err(e) => {
            st.result = e;
            st.last_int = None;
        }
    }
}

fn handle_key_action(st: &mut CalcState, insert: &str) {
    match insert {
        "@C" => {
            st.expr.clear();
            st.result = "0".into();
            st.last_int = Some(0);
            st.just_evaluated = false;
        }
        "@CE" => {
            st.expr.clear();
            st.result = "0".into();
            st.just_evaluated = false;
        }
        "@BS" => {
            st.expr.pop();
            st.just_evaluated = false;
        }
        "@EQ" => evaluate_current(st),
        "@NEG" => {
            let cur = if st.expr.is_empty() {
                st.result.clone()
            } else {
                st.expr.clone()
            };
            if let Some(rest) = cur.strip_prefix("-(").and_then(|r| r.strip_suffix(')')) {
                st.expr = rest.to_string();
            } else if !cur.is_empty() && cur != "0" {
                st.expr = format!("-({cur})");
            }
            st.just_evaluated = false;
        }
        "@INV" => {
            let cur = if st.expr.is_empty() {
                st.result.clone()
            } else {
                st.expr.clone()
            };
            st.expr = format!("1/({cur})");
            evaluate_current(st);
        }
        "@MC" => st.memory = 0.0,
        "@MR" => {
            st.expr.push_str(&format_float(st.memory));
            st.just_evaluated = false;
        }
        "@M+" => {
            if let Ok(r) = eval_calc_expr(&st.result, st.mode, st.deg) {
                st.memory += r.value;
            }
        }
        "@M-" => {
            if let Ok(r) = eval_calc_expr(&st.result, st.mode, st.deg) {
                st.memory -= r.value;
            }
        }
        tok => {
            if st.just_evaluated {
                let starts_op = matches!(
                    tok.chars().next(),
                    Some('+' | '-' | '*' | '/' | '%' | '^' | '<' | '>')
                ) || tok.starts_with(" and")
                    || tok.starts_with(" or")
                    || tok.starts_with(" xor")
                    || tok.starts_with(" mod");
                if starts_op && st.result != "Error" {
                    st.expr = st.result.clone();
                } else if !starts_op {
                    st.expr.clear();
                }
                st.just_evaluated = false;
            }
            if st.mode == CalcMode::Programmer
                && matches!(tok, "A" | "B" | "C" | "D" | "E" | "F")
            {
                let has_0x = st
                    .expr
                    .rsplit(|c: char| !c.is_ascii_alphanumeric())
                    .next()
                    .is_some_and(|w| w.starts_with("0x") || w.starts_with("0X"));
                if !has_0x {
                    st.expr.push_str("0x");
                }
            }
            st.expr.push_str(tok);
            if st.mode == CalcMode::Programmer {
                if let Ok(r) = eval_calc_expr(&st.expr, st.mode, st.deg) {
                    st.last_int = r.int_val;
                    st.result = r.display;
                }
            }
        }
    }
}

unsafe fn draw_pill(
    hdc: windows_sys::Win32::Graphics::Gdi::HDC,
    hwnd: HWND,
    rect: RECT,
    label: &str,
    active: bool,
    hovered: bool,
    danger: bool,
    pal: &ThemePalette,
    font: HFONT,
) {
    let r = dpi_scale(hwnd, 7);
    let fill = if active {
        pal.accent
    } else if danger && hovered {
        pal.danger
    } else if hovered {
        pal.hover
    } else {
        pal.card
    };
    let border = if active {
        pal.accent2
    } else if danger {
        pal.danger
    } else if hovered {
        pal.accent2
    } else {
        pal.border
    };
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
        if active || (danger && hovered) {
            omnishell_ui::rgb(255, 255, 255)
        } else {
            pal.text
        },
    );
    let mut tr = rect;
    let w = to_wide(label);
    DrawTextW(
        hdc,
        w.as_ptr(),
        (w.len() - 1) as i32,
        &mut tr,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
    );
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

        let font_big = make_font(hwnd, 26, true);
        let font_title = make_font(hwnd, 14, true);
        let font_reg = make_font(hwnd, 12, false);
        let font_sm = make_font(hwnd, 11, false);
        let old_bk = SetBkMode(mem_dc, TRANSPARENT as i32);

        // Header bar
        let hdr_h = s(44);
        let panel_br = CreateSolidBrush(pal.panel);
        FillRect(mem_dc, &RECT { left: 0, top: 0, right: w, bottom: hdr_h }, panel_br);
        DeleteObject(panel_br as _);

        let mut mx = s(12);
        let my = s(7);
        let mh = s(30);
        for mode in [
            CalcMode::Standard,
            CalcMode::Scientific,
            CalcMode::Programmer,
            CalcMode::Converter,
        ] {
            let mw = s(92);
            let r = RECT {
                left: mx,
                top: my,
                right: mx + mw,
                bottom: my + mh,
            };
            let id = HitId::Mode(mode);
            draw_pill(
                mem_dc,
                hwnd,
                r,
                mode.label(),
                st.mode == mode,
                st.hovered == Some(id),
                false,
                pal,
                font_reg,
            );
            st.hits.push(HitRect { rect: r, id });
            mx += mw + s(6);
        }

        if st.mode == CalcMode::Scientific {
            let dr = RECT {
                left: w - s(76),
                top: my,
                right: w - s(12),
                bottom: my + mh,
            };
            let id = HitId::DegRad;
            draw_pill(
                mem_dc,
                hwnd,
                dr,
                if st.deg { "DEG" } else { "RAD" },
                true,
                st.hovered == Some(id),
                false,
                pal,
                font_sm,
            );
            st.hits.push(HitRect { rect: dr, id });
        }

        let top = hdr_h + s(10);
        let left_w = (w * 63 / 100).max(s(320));
        let right_x = left_w + s(10);
        let right_w = (w - right_x - s(12)).max(s(140));
        let body_bottom = h - s(12);

        if st.mode == CalcMode::Converter {
            paint_converter(
                mem_dc,
                hwnd,
                st,
                RECT {
                    left: s(12),
                    top,
                    right: left_w,
                    bottom: body_bottom,
                },
                pal,
                font_big,
                font_title,
                font_reg,
                font_sm,
            );
        } else {
            // Display Card
            let disp_h = if st.mode == CalcMode::Programmer {
                s(154)
            } else {
                s(96)
            };
            let disp_rc = RECT {
                left: s(12),
                top,
                right: left_w,
                bottom: top + disp_h,
            };
            let cbr = CreateSolidBrush(pal.card);
            let cpen = CreatePen(PS_SOLID, 1, pal.border);
            let ob = SelectObject(mem_dc, cbr as _);
            let op = SelectObject(mem_dc, cpen as _);
            RoundRect(mem_dc, disp_rc.left, disp_rc.top, disp_rc.right, disp_rc.bottom, s(10), s(10));
            SelectObject(mem_dc, ob);
            SelectObject(mem_dc, op);
            DeleteObject(cbr as _);
            DeleteObject(cpen as _);

            // Copy button top-left of display card
            let copy_r = RECT {
                left: disp_rc.left + s(10),
                top: disp_rc.top + s(8),
                right: disp_rc.left + s(62),
                bottom: disp_rc.top + s(30),
            };
            draw_pill(
                mem_dc,
                hwnd,
                copy_r,
                "Copy",
                false,
                st.hovered == Some(HitId::CopyResult),
                false,
                pal,
                font_sm,
            );
            st.hits.push(HitRect {
                rect: copy_r,
                id: HitId::CopyResult,
            });

            // Expression
            SelectObject(mem_dc, font_reg as _);
            SetTextColor(mem_dc, pal.muted);
            let mut expr_rc = RECT {
                left: copy_r.right + s(10),
                top: disp_rc.top + s(8),
                right: disp_rc.right - s(14),
                bottom: disp_rc.top + s(30),
            };
            let ew = to_wide(if st.expr.is_empty() { " " } else { &st.expr });
            DrawTextW(
                mem_dc,
                ew.as_ptr(),
                (ew.len() - 1) as i32,
                &mut expr_rc,
                DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );

            // Main result
            SelectObject(mem_dc, font_big as _);
            SetTextColor(mem_dc, pal.text);
            let mut res_rc = RECT {
                left: disp_rc.left + s(14),
                top: disp_rc.top + s(34),
                right: disp_rc.right - s(14),
                bottom: disp_rc.top + s(78),
            };
            let rw = to_wide(&st.result);
            DrawTextW(
                mem_dc,
                rw.as_ptr(),
                (rw.len() - 1) as i32,
                &mut res_rc,
                DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );

            if st.mode == CalcMode::Programmer {
                let iv = st.last_int.unwrap_or(0);
                let (hx, dc, oc, bn) = format_programmer_bases(iv);
                let bases = [
                    ("HEX", hx),
                    ("DEC", dc),
                    ("OCT", oc),
                    ("BIN", bn),
                ];
                SelectObject(mem_dc, font_sm as _);
                for (bi, (lbl, val)) in bases.iter().enumerate() {
                    let by = disp_rc.top + s(82) + (bi as i32) * s(17);
                    SetTextColor(mem_dc, pal.accent2);
                    let mut lrc = RECT {
                        left: disp_rc.left + s(14),
                        top: by,
                        right: disp_rc.left + s(54),
                        bottom: by + s(16),
                    };
                    let lw = to_wide(lbl);
                    DrawTextW(mem_dc, lw.as_ptr(), (lw.len() - 1) as i32, &mut lrc, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

                    SetTextColor(mem_dc, pal.text);
                    let mut vrc = RECT {
                        left: disp_rc.left + s(56),
                        top: by,
                        right: disp_rc.right - s(14),
                        bottom: by + s(16),
                    };
                    let vw = to_wide(val);
                    DrawTextW(mem_dc, vw.as_ptr(), (vw.len() - 1) as i32, &mut vrc, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
                }
            }

            // Keypad Card
            let keys_top = disp_rc.bottom + s(10);
            let (keys, cols): (&[KeySpec], i32) = match st.mode {
                CalcMode::Standard => (STD_KEYS, 4),
                CalcMode::Scientific => (SCI_KEYS, 5),
                CalcMode::Programmer => (PROG_KEYS, 5),
                CalcMode::Converter => (&[], 4),
            };
            let rows = (keys.len() as i32 + cols - 1) / cols;
            let gap = s(6);
            let kw = ((left_w - s(12) - gap * (cols - 1)) / cols).max(s(36));
            let kh = ((body_bottom - keys_top - gap * (rows - 1)) / rows).max(s(28));

            for (idx, k) in keys.iter().enumerate() {
                let c = (idx as i32) % cols;
                let r = (idx as i32) / cols;
                let x0 = s(12) + c * (kw + gap);
                let y0 = keys_top + r * (kh + gap);
                let kr = RECT {
                    left: x0,
                    top: y0,
                    right: x0 + kw,
                    bottom: y0 + kh,
                };
                let id = HitId::Key(idx);
                draw_pill(
                    mem_dc,
                    hwnd,
                    kr,
                    k.label,
                    k.accent,
                    st.hovered == Some(id),
                    k.danger,
                    pal,
                    font_title,
                );
                st.hits.push(HitRect { rect: kr, id });
            }
        }

        // Right Column: History Tape Card
        let hist_rc = RECT {
            left: right_x,
            top,
            right: right_x + right_w,
            bottom: body_bottom,
        };
        let hbr = CreateSolidBrush(pal.card);
        let hpen = CreatePen(PS_SOLID, 1, pal.border);
        let ob = SelectObject(mem_dc, hbr as _);
        let op = SelectObject(mem_dc, hpen as _);
        RoundRect(mem_dc, hist_rc.left, hist_rc.top, hist_rc.right, hist_rc.bottom, s(10), s(10));
        SelectObject(mem_dc, ob);
        SelectObject(mem_dc, op);
        DeleteObject(hbr as _);
        DeleteObject(hpen as _);

        SelectObject(mem_dc, font_title as _);
        SetTextColor(mem_dc, pal.text);
        let mut htitle = RECT {
            left: hist_rc.left + s(12),
            top: hist_rc.top + s(8),
            right: hist_rc.right - s(76),
            bottom: hist_rc.top + s(34),
        };
        let htw = to_wide("History Tape");
        DrawTextW(mem_dc, htw.as_ptr(), (htw.len() - 1) as i32, &mut htitle, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

        let clr_r = RECT {
            left: hist_rc.right - s(66),
            top: hist_rc.top + s(10),
            right: hist_rc.right - s(10),
            bottom: hist_rc.top + s(32),
        };
        draw_pill(
            mem_dc,
            hwnd,
            clr_r,
            "Clear",
            false,
            st.hovered == Some(HitId::ClearHistory),
            false,
            pal,
            font_sm,
        );
        st.hits.push(HitRect {
            rect: clr_r,
            id: HitId::ClearHistory,
        });

        let mut hy = hist_rc.top + s(40);
        let item_h = s(42);
        if st.history.is_empty() {
            SelectObject(mem_dc, font_sm as _);
            SetTextColor(mem_dc, pal.muted);
            let mut er = RECT {
                left: hist_rc.left + s(12),
                top: hy + s(8),
                right: hist_rc.right - s(12),
                bottom: hy + s(32),
            };
            let ew = to_wide("No calculations yet");
            DrawTextW(mem_dc, ew.as_ptr(), (ew.len() - 1) as i32, &mut er, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        } else {
            for (idx, item) in st.history.iter().enumerate().skip(st.history_scroll) {
                if hy + item_h > hist_rc.bottom - s(8) {
                    break;
                }
                let ir = RECT {
                    left: hist_rc.left + s(8),
                    top: hy,
                    right: hist_rc.right - s(8),
                    bottom: hy + item_h - s(4),
                };
                let id = HitId::HistoryRow(idx);
                if st.hovered == Some(id) {
                    let br = CreateSolidBrush(pal.hover);
                    let pen = CreatePen(PS_SOLID, 1, pal.border);
                    let ob2 = SelectObject(mem_dc, br as _);
                    let op2 = SelectObject(mem_dc, pen as _);
                    RoundRect(mem_dc, ir.left, ir.top, ir.right, ir.bottom, s(6), s(6));
                    SelectObject(mem_dc, ob2);
                    SelectObject(mem_dc, op2);
                    DeleteObject(br as _);
                    DeleteObject(pen as _);
                }
                st.hits.push(HitRect { rect: ir, id });

                SelectObject(mem_dc, font_sm as _);
                SetTextColor(mem_dc, pal.muted);
                let mut r1 = RECT {
                    left: ir.left + s(6),
                    top: ir.top + s(2),
                    right: ir.right - s(6),
                    bottom: ir.top + s(18),
                };
                let w1 = to_wide(&format!("{} =", item.expr));
                DrawTextW(mem_dc, w1.as_ptr(), (w1.len() - 1) as i32, &mut r1, DT_RIGHT | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);

                SelectObject(mem_dc, font_title as _);
                SetTextColor(mem_dc, pal.accent2);
                let mut r2 = RECT {
                    left: ir.left + s(6),
                    top: ir.top + s(17),
                    right: ir.right - s(6),
                    bottom: ir.bottom - s(2),
                };
                let w2 = to_wide(&item.result);
                DrawTextW(mem_dc, w2.as_ptr(), (w2.len() - 1) as i32, &mut r2, DT_RIGHT | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);

                hy += item_h;
            }
        }

        SetBkMode(mem_dc, old_bk);
        DeleteObject(font_big as _);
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

#[allow(clippy::too_many_arguments)]
unsafe fn paint_converter(
    hdc: windows_sys::Win32::Graphics::Gdi::HDC,
    hwnd: HWND,
    st: &mut CalcState,
    rc: RECT,
    pal: &ThemePalette,
    font_big: HFONT,
    font_title: HFONT,
    font_reg: HFONT,
    font_sm: HFONT,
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

    // Category pills
    let mut cx = rc.left + s(12);
    let cy = rc.top + s(12);
    let cw = ((rc.right - rc.left - s(24) - s(5) * 5) / 6).max(s(50));
    for (ci, cat) in UNIT_CATEGORIES.iter().enumerate() {
        let cr = RECT {
            left: cx,
            top: cy,
            right: cx + cw,
            bottom: cy + s(28),
        };
        let id = HitId::UnitCat(ci);
        draw_pill(
            hdc,
            hwnd,
            cr,
            cat.name,
            st.unit_cat == ci,
            st.hovered == Some(id),
            false,
            pal,
            font_sm,
        );
        st.hits.push(HitRect { rect: cr, id });
        cx += cw + s(5);
    }

    // Label above unit_edit
    SelectObject(hdc, font_reg as _);
    SetTextColor(hdc, pal.muted);
    let mut lbl = RECT {
        left: rc.left + s(12),
        top: rc.top + s(54),
        right: rc.right - s(12),
        bottom: rc.top + s(76),
    };
    let lw = to_wide("Input Value:");
    DrawTextW(hdc, lw.as_ptr(), (lw.len() - 1) as i32, &mut lbl, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    // Note: unit_edit is positioned at (24, 162) .. (left_w - 24, 192)
    let cat = &UNIT_CATEGORIES[st.unit_cat.min(UNIT_CATEGORIES.len() - 1)];
    let from_idx = st.unit_from.min(cat.units.len() - 1);
    let to_idx = st.unit_to.min(cat.units.len() - 1);

    // From unit pills
    let fy = rc.top + s(152);
    let mut fx = rc.left + s(12);
    let uw = s(52);
    for (ui, (uname, _)) in cat.units.iter().enumerate() {
        let ur = RECT {
            left: fx,
            top: fy,
            right: fx + uw,
            bottom: fy + s(26),
        };
        let id = HitId::UnitFrom(ui);
        draw_pill(hdc, hwnd, ur, uname, from_idx == ui, st.hovered == Some(id), false, pal, font_sm);
        st.hits.push(HitRect { rect: ur, id });
        fx += uw + s(5);
    }

    // Swap button
    let swap_r = RECT {
        left: rc.left + s(12),
        top: fy + s(38),
        right: rc.left + s(112),
        bottom: fy + s(66),
    };
    draw_pill(hdc, hwnd, swap_r, "⇄ Swap", false, st.hovered == Some(HitId::UnitSwap), false, pal, font_sm);
    st.hits.push(HitRect { rect: swap_r, id: HitId::UnitSwap });

    // To unit pills
    let ty = fy + s(78);
    let mut tx = rc.left + s(12);
    for (ui, (uname, _)) in cat.units.iter().enumerate() {
        let ur = RECT {
            left: tx,
            top: ty,
            right: tx + uw,
            bottom: ty + s(26),
        };
        let id = HitId::UnitTo(ui);
        draw_pill(hdc, hwnd, ur, uname, to_idx == ui, st.hovered == Some(id), false, pal, font_sm);
        st.hits.push(HitRect { rect: ur, id });
        tx += uw + s(5);
    }

    // Result card
    let val = st.unit_input.trim().parse::<f64>().unwrap_or(0.0);
    let converted = convert_unit(st.unit_cat, from_idx, to_idx, val).unwrap_or(0.0);
    let res_text = format!(
        "{} {} = {} {}",
        format_float(val),
        cat.units[from_idx].0,
        format_float(converted),
        cat.units[to_idx].0
    );
    let res_box = RECT {
        left: rc.left + s(12),
        top: ty + s(40),
        right: rc.right - s(12),
        bottom: (rc.bottom - s(12)).max(ty + s(110)),
    };
    let rbr = CreateSolidBrush(pal.panel);
    let rpen = CreatePen(PS_SOLID, 1, pal.accent);
    let ob2 = SelectObject(hdc, rbr as _);
    let op2 = SelectObject(hdc, rpen as _);
    RoundRect(hdc, res_box.left, res_box.top, res_box.right, res_box.bottom, s(8), s(8));
    SelectObject(hdc, ob2);
    SelectObject(hdc, op2);
    DeleteObject(rbr as _);
    DeleteObject(rpen as _);

    SelectObject(hdc, font_big as _);
    SetTextColor(hdc, pal.accent2);
    let mut rtxt = res_box;
    let rw = to_wide(&res_text);
    DrawTextW(hdc, rw.as_ptr(), (rw.len() - 1) as i32, &mut rtxt, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
    let _ = font_title;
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
            let hinst = GetModuleHandleW(std::ptr::null());
            let unit_edit = CreateWindowExW(
                0,
                to_wide("EDIT").as_ptr(),
                to_wide("1").as_ptr(),
                WS_CHILD | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32,
                24,
                162,
                280,
                30,
                hwnd,
                IDC_UNIT_EDIT as _,
                hinst,
                std::ptr::null(),
            );
            let font = make_font(hwnd, 14, false);
            SendMessageW(unit_edit, WM_SETFONT, font as WPARAM, 1);
            let edit_bg_brush = CreateSolidBrush(pal.panel) as isize;

            STATE.with(|c| {
                *c.borrow_mut() = Some(CalcState {
                    theme_id: cfg.theme_id,
                    mode: CalcMode::Standard,
                    deg: true,
                    expr: String::new(),
                    result: "0".into(),
                    last_int: Some(0),
                    memory: 0.0,
                    just_evaluated: false,
                    history: Vec::new(),
                    history_scroll: 0,
                    unit_cat: 0,
                    unit_from: 2, // m
                    unit_to: 3,   // km
                    unit_input: "1".into(),
                    unit_edit,
                    edit_font: font,
                    edit_bg_brush,
                    hits: Vec::new(),
                    hovered: None,
                    tracking_leave: false,
                });
            });
            layout_unit_edit(hwnd);
            SetTimer(hwnd, TIMER_TRIM, 30_000, None);
            empty_working_set();
            0
        }
        WM_ERASEBKGND => 1,
        WM_SIZE => {
            layout_unit_edit(hwnd);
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
        WM_COMMAND => {
            let id = (wp & 0xFFFF) as usize;
            let code = ((wp >> 16) & 0xFFFF) as u32;
            if id == IDC_UNIT_EDIT && code == EN_CHANGE {
                let eh = STATE.with(|c| c.borrow().as_ref().map(|s| s.unit_edit));
                if let Some(h) = eh {
                    let mut buf = [0u16; 128];
                    let n = GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32);
                    let txt = if n > 0 {
                        String::from_utf16_lossy(&buf[..n as usize])
                    } else {
                        String::new()
                    };
                    STATE.with(|c| {
                        if let Some(st) = c.borrow_mut().as_mut() {
                            st.unit_input = txt;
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
        WM_LBUTTONDOWN => {
            let x = (lp & 0xFFFF) as i16 as i32;
            let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
            let hit = hit_test(x, y);
            let mut relayout = false;
            let mut copy_str: Option<String> = None;

            STATE.with(|c| {
                if let Some(st) = c.borrow_mut().as_mut() {
                    match hit {
                        Some(HitId::Mode(m)) => {
                            if st.mode != m {
                                st.mode = m;
                                relayout = true;
                                if m == CalcMode::Programmer {
                                    if let Ok(r) = eval_calc_expr(
                                        if st.expr.is_empty() { &st.result } else { &st.expr },
                                        m,
                                        st.deg,
                                    ) {
                                        st.last_int = r.int_val;
                                    }
                                }
                            }
                        }
                        Some(HitId::DegRad) => st.deg = !st.deg,
                        Some(HitId::Key(idx)) => {
                            let keys = match st.mode {
                                CalcMode::Standard => STD_KEYS,
                                CalcMode::Scientific => SCI_KEYS,
                                CalcMode::Programmer => PROG_KEYS,
                                CalcMode::Converter => &[],
                            };
                            if let Some(k) = keys.get(idx) {
                                handle_key_action(st, k.insert);
                            }
                        }
                        Some(HitId::CopyResult) => copy_str = Some(st.result.clone()),
                        Some(HitId::ClearHistory) => {
                            st.history.clear();
                            st.history_scroll = 0;
                        }
                        Some(HitId::HistoryRow(idx)) => {
                            if let Some(item) = st.history.get(idx).cloned() {
                                st.expr = item.expr;
                                st.result = item.result;
                                st.just_evaluated = false;
                            }
                        }
                        Some(HitId::UnitCat(ci)) => {
                            st.unit_cat = ci;
                            st.unit_from = 0;
                            st.unit_to = if UNIT_CATEGORIES[ci].units.len() > 1 { 1 } else { 0 };
                        }
                        Some(HitId::UnitFrom(ui)) => st.unit_from = ui,
                        Some(HitId::UnitTo(ui)) => st.unit_to = ui,
                        Some(HitId::UnitSwap) => {
                            std::mem::swap(&mut st.unit_from, &mut st.unit_to);
                        }
                        None => {}
                    }
                }
            });

            if relayout {
                layout_unit_edit(hwnd);
                let is_conv = STATE.with(|c| c.borrow().as_ref().is_some_and(|s| s.mode == CalcMode::Converter));
                if !is_conv {
                    SetFocus(hwnd);
                }
            }
            if let Some(s) = copy_str {
                copy_text_to_clipboard(hwnd, &s);
            }
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp >> 16) as i16) as i32;
            let step = -(delta / 120);
            STATE.with(|c| {
                if let Some(st) = c.borrow_mut().as_mut() {
                    let max_s = st.history.len().saturating_sub(1);
                    st.history_scroll = (st.history_scroll as isize + step as isize).clamp(0, max_s as isize) as usize;
                }
            });
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_KEYDOWN => {
            let vk = wp as u16;
            let ctrl = (GetKeyState(VK_CONTROL as i32) as u16 & 0x8000) != 0;
            if ctrl {
                let mut relayout = false;
                let mut copy_res: Option<String> = None;
                STATE.with(|c| {
                    if let Some(st) = c.borrow_mut().as_mut() {
                        match vk {
                            x if x == b'C' as u16 => copy_res = Some(st.result.clone()),
                            x if x == b'1' as u16 => { st.mode = CalcMode::Standard; relayout = true; }
                            x if x == b'2' as u16 => { st.mode = CalcMode::Scientific; relayout = true; }
                            x if x == b'3' as u16 => { st.mode = CalcMode::Programmer; relayout = true; }
                            x if x == b'4' as u16 => { st.mode = CalcMode::Converter; relayout = true; }
                            _ => {}
                        }
                    }
                });
                if let Some(s) = copy_res {
                    copy_text_to_clipboard(hwnd, &s);
                }
                if relayout {
                    layout_unit_edit(hwnd);
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                return 0;
            }
            match vk {
                x if x == VK_RETURN => {
                    STATE.with(|c| {
                        if let Some(st) = c.borrow_mut().as_mut() {
                            handle_key_action(st, "@EQ");
                        }
                    });
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                x if x == VK_BACK => {
                    STATE.with(|c| {
                        if let Some(st) = c.borrow_mut().as_mut() {
                            handle_key_action(st, "@BS");
                        }
                    });
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                x if x == VK_ESCAPE => {
                    STATE.with(|c| {
                        if let Some(st) = c.borrow_mut().as_mut() {
                            handle_key_action(st, "@C");
                        }
                    });
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                _ => {}
            }
            0
        }
        WM_CHAR => {
            let ch = char::from_u32(wp as u32);
            if let Some(c) = ch {
                if c.is_ascii_digit()
                    || matches!(
                        c,
                        '.' | '+' | '-' | '*' | '/' | '%' | '^' | '(' | ')' | '&' | '|' | '~' | '!'
                            | '<' | '>' | 'a'..='f' | 'A'..='F' | 'x' | 'X' | 'o'
                    )
                {
                    let s = c.to_string();
                    STATE.with(|cell| {
                        if let Some(st) = cell.borrow_mut().as_mut() {
                            if st.mode != CalcMode::Converter {
                                handle_key_action(st, &s);
                            }
                        }
                    });
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                } else if c == '=' {
                    STATE.with(|cell| {
                        if let Some(st) = cell.borrow_mut().as_mut() {
                            handle_key_action(st, "@EQ");
                        }
                    });
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
            }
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
    fn test_standard_and_scientific_calc() {
        assert_eq!(eval_calc_expr("2+2*3", CalcMode::Standard, true).unwrap().display, "8");
        assert_eq!(eval_calc_expr("sqrt(144)+2^3", CalcMode::Scientific, true).unwrap().display, "20");
        let s = eval_calc_expr("sin(30)", CalcMode::Scientific, true).unwrap().value;
        assert!((s - 0.5).abs() < 1e-9);
        assert_eq!(eval_calc_expr("5!", CalcMode::Scientific, true).unwrap().display, "120");
    }

    #[test]
    fn test_programmer_bases_and_bitwise() {
        let r = eval_calc_expr("0xFF and 0b10101010", CalcMode::Programmer, true).unwrap();
        assert_eq!(r.int_val, Some(0xAA));
        let (hex, dec, oct, bin) = format_programmer_bases(0xAA);
        assert_eq!(hex, "AA");
        assert_eq!(dec, "170");
        assert_eq!(oct, "252");
        assert_eq!(bin, "1010 1010");
        assert_eq!(eval_calc_expr("1<<10", CalcMode::Programmer, true).unwrap().int_val, Some(1024));
    }

    #[test]
    fn test_unit_converter() {
        let km = convert_unit(0, 2, 3, 2500.0).unwrap();
        assert!((km - 2.5).abs() < 1e-9);
        let f = convert_unit(2, 0, 1, 100.0).unwrap();
        assert!((f - 212.0).abs() < 1e-9);
        let mib = convert_unit(3, 5, 6, 2048.0).unwrap();
        assert!((mib - 2.0).abs() < 1e-9);
    }
}
