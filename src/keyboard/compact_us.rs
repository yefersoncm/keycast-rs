//! Compact 75% US keyboard layout (graphite low-profile style).
//!
//! Geometry measured in `1u` letter-key pitch units across 6 rows (`15.0u` wide
//! by `5.80u` tall):
//! - Row 0 (`h = 0.72u`, `y = 0.00u`): 15 × `1.0u` function/media keys (`esc`..`del`)
//! - Row 1 (`h = 1.00u`, `y = 0.72u`): 13 × `1.0u` (`~`..`=`) + `2.0u` `backspace`
//! - Row 2 (`h = 1.00u`, `y = 1.72u`): `1.5u` `tab` + 12 × `1.0u` (`Q`..`]`) + `1.5u` `\`
//! - Row 3 (`h = 1.00u`, `y = 2.72u`): `1.75u` `caps lock` + 11 × `1.0u` (`A`..`'`) + `2.25u` `enter`
//! - Row 4 (`h = 1.00u`, `y = 3.72u`): `2.25u` `shift` + 10 × `1.0u` (`Z`..`/`) + `2.75u` `shift`
//! - Row 5 (`h = 1.08u`, `y = 4.72u`): `1.125u` `ctrl` + `1.0u` `fn` + `1.0625u` `start`
//!   + `1.0625u` `alt` + `5.5u` `space` + `1.0625u` `alt` + `1.0625u` `ctrl`
//!   + `0.125u` cluster gap + inverted-T half-height (`0.54u`) arrows `←`, `↑`/`↓`, `→`.

use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

use super::{
    hidpp_key, vk, ArrowDir, KeyDef, KeyIcon, KeyStyle, KeyboardLayout, LayoutFamily, TextAlign,
    FN_KEY,
};

pub const ID: &str = "compact-us";
pub const DISPLAY_NAME: &str = "Compacto 75% US (tipo MX Keys Mini)";

const R0_Y: f32 = 0.0;
const R0_H: f32 = 0.72;

const R1_Y: f32 = 0.72;
const R2_Y: f32 = 1.72;
const R3_Y: f32 = 2.72;
const R4_Y: f32 = 3.72;
const STD_H: f32 = 1.0;

const R5_Y: f32 = 4.72;
const R5_H: f32 = 1.08;
const ARROW_H: f32 = 0.54;
const ARROW_BOT_Y: f32 = R5_Y + ARROW_H;

pub static LAYOUT: KeyboardLayout = KeyboardLayout {
    id: ID,
    display_name: DISPLAY_NAME,
    family: LayoutFamily::MxKeysMini,
    width_u: 15.0,
    tkl_width_u: 15.0,
    height_u: R5_Y + R5_H,
    keys: KEYS,
    numpad_start: None,
};

const fn fn_key(
    col: usize,
    primary: &'static str,
    secondary: Option<&'static str>,
    icon: Option<KeyIcon>,
    codes: &'static [(u32, u32)],
) -> KeyDef {
    KeyDef {
        x: col as f32,
        y: R0_Y,
        w: 1.0,
        h: R0_H,
        primary,
        secondary,
        codes,
        alt_gr: None,
        style: KeyStyle::FnRow { icon },
    }
}

const fn dual_1u(
    x: f32,
    y: f32,
    primary: &'static str,
    secondary: &'static str,
    codes: &'static [(u32, u32)],
) -> KeyDef {
    KeyDef {
        x,
        y,
        w: 1.0,
        h: STD_H,
        primary,
        secondary: Some(secondary),
        codes,
        alt_gr: None,
        style: KeyStyle::DualSymbol { dish: true },
    }
}

const fn alpha_1u(
    x: f32,
    y: f32,
    primary: &'static str,
    homing: bool,
    codes: &'static [(u32, u32)],
) -> KeyDef {
    KeyDef {
        x,
        y,
        w: 1.0,
        h: STD_H,
        primary,
        secondary: None,
        codes,
        alt_gr: None,
        style: KeyStyle::Alpha { homing },
    }
}

#[allow(clippy::too_many_arguments)] // flat key-table constructor; a struct literal would be noisier
const fn word_key(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    primary: &'static str,
    align: TextAlign,
    led_dot: bool,
    codes: &'static [(u32, u32)],
) -> KeyDef {
    KeyDef {
        x,
        y,
        w,
        h,
        primary,
        secondary: None,
        codes,
        alt_gr: None,
        style: KeyStyle::Word { align, led_dot },
    }
}

static KEYS: &[KeyDef] = &[
    // ── Row 0: Esc + F1..F12 + Ins + Del (15 × 1.0u) ────────────────────────
    // esc also lights when the keyboard reports fn+esc (the fn lock toggle).
    fn_key(0, "esc", None, None, &[vk(VK_ESCAPE), hidpp_key(0)]),
    // Each top-row key lights for its F-key, for its special function when
    // Windows sees one, and for the HID++ report of the keyboard when Logi
    // Options+ handles it. Which one needs fn depends on the fn lock.
    // F1–F3: Easy-Switch channels 1/2/3 (the switch itself stays in the keyboard).
    fn_key(
        1,
        "1",
        Some("F1"),
        Some(KeyIcon::EasySwitch),
        &[vk(VK_F1), hidpp_key(1)],
    ),
    fn_key(
        2,
        "2",
        Some("F2"),
        Some(KeyIcon::EasySwitch),
        &[vk(VK_F2), hidpp_key(2)],
    ),
    fn_key(
        3,
        "3",
        Some("F3"),
        Some(KeyIcon::EasySwitch),
        &[vk(VK_F3), hidpp_key(3)],
    ),
    // F4–F5: Backlight down/up (handled inside the keyboard).
    fn_key(
        4,
        "−",
        Some("F4"),
        Some(KeyIcon::BacklightDown),
        &[vk(VK_F4), hidpp_key(4)],
    ),
    fn_key(
        5,
        "+",
        Some("F5"),
        Some(KeyIcon::BacklightUp),
        &[vk(VK_F5), hidpp_key(5)],
    ),
    // F6–F9: dictation, emoji, capture, mic mute.
    fn_key(
        6,
        "dict",
        Some("F6"),
        Some(KeyIcon::Dictation),
        &[vk(VK_F6), hidpp_key(6)],
    ),
    fn_key(
        7,
        "emoji",
        Some("F7"),
        Some(KeyIcon::Emoji),
        &[vk(VK_F7), hidpp_key(7)],
    ),
    fn_key(
        8,
        "snip",
        Some("F8"),
        Some(KeyIcon::Capture),
        &[vk(VK_F8), hidpp_key(8)],
    ),
    fn_key(
        9,
        "mic",
        Some("F9"),
        Some(KeyIcon::MicMute),
        &[vk(VK_F9), hidpp_key(9)],
    ),
    // F10–F12 + Ins: dual F-key and media/volume bindings.
    fn_key(
        10,
        "play",
        Some("F10"),
        Some(KeyIcon::PlayPause),
        &[vk(VK_F10), vk(VK_MEDIA_PLAY_PAUSE), hidpp_key(10)],
    ),
    fn_key(
        11,
        "mute",
        Some("F11"),
        Some(KeyIcon::VolumeMute),
        &[vk(VK_F11), vk(VK_VOLUME_MUTE), hidpp_key(11)],
    ),
    fn_key(
        12,
        "vol−",
        Some("F12"),
        Some(KeyIcon::VolumeDown),
        &[vk(VK_F12), vk(VK_VOLUME_DOWN), hidpp_key(12)],
    ),
    fn_key(
        13,
        "vol+",
        Some("ins"),
        Some(KeyIcon::VolumeUp),
        &[vk(VK_INSERT), vk(VK_VOLUME_UP), hidpp_key(13)],
    ),
    fn_key(14, "del", None, None, &[vk(VK_DELETE), hidpp_key(14)]),
    // ── Row 1: ` 1..0 - = + Backspace (13 × 1.0u + 2.0u = 15.0u) ────────────
    dual_1u(0.0, R1_Y, "`", "~", &[vk(VK_OEM_3)]),
    dual_1u(1.0, R1_Y, "1", "!", &[vk(b'1' as u16)]),
    dual_1u(2.0, R1_Y, "2", "@", &[vk(b'2' as u16)]),
    dual_1u(3.0, R1_Y, "3", "#", &[vk(b'3' as u16)]),
    dual_1u(4.0, R1_Y, "4", "$", &[vk(b'4' as u16)]),
    dual_1u(5.0, R1_Y, "5", "%", &[vk(b'5' as u16)]),
    dual_1u(6.0, R1_Y, "6", "^", &[vk(b'6' as u16)]),
    dual_1u(7.0, R1_Y, "7", "&", &[vk(b'7' as u16)]),
    dual_1u(8.0, R1_Y, "8", "*", &[vk(b'8' as u16)]),
    dual_1u(9.0, R1_Y, "9", "(", &[vk(b'9' as u16)]),
    dual_1u(10.0, R1_Y, "0", ")", &[vk(b'0' as u16)]),
    dual_1u(11.0, R1_Y, "-", "_", &[vk(VK_OEM_MINUS)]),
    dual_1u(12.0, R1_Y, "=", "+", &[vk(VK_OEM_PLUS)]),
    word_key(
        13.0,
        R1_Y,
        2.0,
        STD_H,
        "backspace",
        TextAlign::Center,
        false,
        &[vk(VK_BACK)],
    ),
    // ── Row 2: Tab + Q..P + [ ] + \ (1.5u + 12 × 1.0u + 1.5u = 15.0u) ───────
    word_key(
        0.0,
        R2_Y,
        1.5,
        STD_H,
        "tab",
        TextAlign::Left,
        false,
        &[vk(VK_TAB)],
    ),
    alpha_1u(1.5, R2_Y, "Q", false, &[vk(b'Q' as u16)]),
    alpha_1u(2.5, R2_Y, "W", false, &[vk(b'W' as u16)]),
    alpha_1u(3.5, R2_Y, "E", false, &[vk(b'E' as u16)]),
    alpha_1u(4.5, R2_Y, "R", false, &[vk(b'R' as u16)]),
    alpha_1u(5.5, R2_Y, "T", false, &[vk(b'T' as u16)]),
    alpha_1u(6.5, R2_Y, "Y", false, &[vk(b'Y' as u16)]),
    alpha_1u(7.5, R2_Y, "U", false, &[vk(b'U' as u16)]),
    alpha_1u(8.5, R2_Y, "I", false, &[vk(b'I' as u16)]),
    alpha_1u(9.5, R2_Y, "O", false, &[vk(b'O' as u16)]),
    alpha_1u(10.5, R2_Y, "P", false, &[vk(b'P' as u16)]),
    dual_1u(11.5, R2_Y, "[", "{", &[vk(VK_OEM_4)]),
    dual_1u(12.5, R2_Y, "]", "}", &[vk(VK_OEM_6)]),
    KeyDef {
        x: 13.5,
        y: R2_Y,
        w: 1.5,
        h: STD_H,
        primary: "\\",
        secondary: Some("|"),
        codes: &[vk(VK_OEM_5)],
        alt_gr: None,
        style: KeyStyle::DualSymbol { dish: false },
    },
    // ── Row 3: Caps Lock + A..L + ; ' + Enter (1.75u + 11 × 1.0u + 2.25u) ───
    word_key(
        0.0,
        R3_Y,
        1.75,
        STD_H,
        "caps lock",
        TextAlign::Left,
        true,
        &[vk(VK_CAPITAL)],
    ),
    alpha_1u(1.75, R3_Y, "A", false, &[vk(b'A' as u16)]),
    alpha_1u(2.75, R3_Y, "S", false, &[vk(b'S' as u16)]),
    alpha_1u(3.75, R3_Y, "D", false, &[vk(b'D' as u16)]),
    alpha_1u(4.75, R3_Y, "F", true, &[vk(b'F' as u16)]),
    alpha_1u(5.75, R3_Y, "G", false, &[vk(b'G' as u16)]),
    alpha_1u(6.75, R3_Y, "H", false, &[vk(b'H' as u16)]),
    alpha_1u(7.75, R3_Y, "J", true, &[vk(b'J' as u16)]),
    alpha_1u(8.75, R3_Y, "K", false, &[vk(b'K' as u16)]),
    alpha_1u(9.75, R3_Y, "L", false, &[vk(b'L' as u16)]),
    dual_1u(10.75, R3_Y, ";", ":", &[vk(VK_OEM_1)]),
    dual_1u(11.75, R3_Y, "'", "\"", &[vk(VK_OEM_7)]),
    word_key(
        12.75,
        R3_Y,
        2.25,
        STD_H,
        "enter",
        TextAlign::Right,
        false,
        &[vk(VK_RETURN)],
    ),
    // ── Row 4: LShift + Z..M + , . / + RShift (2.25u + 10 × 1.0u + 2.75u) ───
    word_key(
        0.0,
        R4_Y,
        2.25,
        STD_H,
        "shift",
        TextAlign::Left,
        false,
        &[vk(VK_LSHIFT)],
    ),
    alpha_1u(2.25, R4_Y, "Z", false, &[vk(b'Z' as u16)]),
    alpha_1u(3.25, R4_Y, "X", false, &[vk(b'X' as u16)]),
    alpha_1u(4.25, R4_Y, "C", false, &[vk(b'C' as u16)]),
    alpha_1u(5.25, R4_Y, "V", false, &[vk(b'V' as u16)]),
    alpha_1u(6.25, R4_Y, "B", false, &[vk(b'B' as u16)]),
    alpha_1u(7.25, R4_Y, "N", false, &[vk(b'N' as u16)]),
    alpha_1u(8.25, R4_Y, "M", false, &[vk(b'M' as u16)]),
    dual_1u(9.25, R4_Y, ",", "<", &[vk(VK_OEM_COMMA)]),
    dual_1u(10.25, R4_Y, ".", ">", &[vk(VK_OEM_PERIOD)]),
    dual_1u(11.25, R4_Y, "/", "?", &[vk(VK_OEM_2)]),
    word_key(
        12.25,
        R4_Y,
        2.75,
        STD_H,
        "shift",
        TextAlign::Right,
        false,
        &[vk(VK_RSHIFT)],
    ),
    // ── Row 5: Modifiers + Space + Modifiers + Inverted-T Arrows ─────────────
    word_key(
        0.0,
        R5_Y,
        1.125,
        R5_H,
        "ctrl",
        TextAlign::Center,
        false,
        &[vk(VK_LCONTROL)],
    ),
    // `fn` reports nothing itself; it lights next to a key only fn produces.
    word_key(
        1.125,
        R5_Y,
        1.0,
        R5_H,
        "fn",
        TextAlign::Center,
        false,
        &[FN_KEY],
    ),
    word_key(
        2.125,
        R5_Y,
        1.0625,
        R5_H,
        "start",
        TextAlign::Center,
        false,
        &[vk(VK_LWIN)],
    ),
    word_key(
        3.1875,
        R5_Y,
        1.0625,
        R5_H,
        "alt",
        TextAlign::Center,
        false,
        &[vk(VK_LMENU)],
    ),
    KeyDef {
        x: 4.25,
        y: R5_Y,
        w: 5.5,
        h: R5_H,
        primary: "space",
        secondary: None,
        codes: &[vk(VK_SPACE)],
        alt_gr: None,
        style: KeyStyle::Space,
    },
    word_key(
        9.75,
        R5_Y,
        1.0625,
        R5_H,
        "alt",
        TextAlign::Center,
        false,
        &[vk(VK_RMENU)],
    ),
    word_key(
        10.8125,
        R5_Y,
        1.0625,
        R5_H,
        "ctrl",
        TextAlign::Center,
        false,
        &[vk(VK_RCONTROL)],
    ),
    // Inverted-T half-height arrows after a 0.125u cluster separation (12.0..15.0u).
    KeyDef {
        x: 12.0,
        y: ARROW_BOT_Y,
        w: 1.0,
        h: ARROW_H,
        primary: "\u{2190}",
        secondary: None,
        // fn + arrow arrives as Home.
        codes: &[vk(VK_LEFT), vk(VK_HOME)],
        alt_gr: None,
        style: KeyStyle::Arrow {
            dir: ArrowDir::Left,
        },
    },
    KeyDef {
        x: 13.0,
        y: R5_Y,
        w: 1.0,
        h: ARROW_H,
        primary: "\u{2191}",
        secondary: None,
        // fn + arrow arrives as Prior.
        codes: &[vk(VK_UP), vk(VK_PRIOR)],
        alt_gr: None,
        style: KeyStyle::Arrow { dir: ArrowDir::Up },
    },
    KeyDef {
        x: 13.0,
        y: ARROW_BOT_Y,
        w: 1.0,
        h: ARROW_H,
        primary: "\u{2193}",
        secondary: None,
        // fn + arrow arrives as Next.
        codes: &[vk(VK_DOWN), vk(VK_NEXT)],
        alt_gr: None,
        style: KeyStyle::Arrow {
            dir: ArrowDir::Down,
        },
    },
    KeyDef {
        x: 14.0,
        y: ARROW_BOT_Y,
        w: 1.0,
        h: ARROW_H,
        primary: "\u{2192}",
        secondary: None,
        // fn + arrow arrives as End.
        codes: &[vk(VK_RIGHT), vk(VK_END)],
        alt_gr: None,
        style: KeyStyle::Arrow {
            dir: ArrowDir::Right,
        },
    },
];
