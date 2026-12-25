//! Static keyboard layout definitions for Keyboard Mode.
//!
//! Each layout describes a physical keyboard in normalized pitch units
//! (`1.0u` = center-to-center pitch of a standard letter key) together with
//! primary/secondary legends, surface styling, and the normalized [`KeyId`]s
//! that illuminate each key. Keys with an empty `codes` slice are rendered in
//! a dimmed style and never light up. The `fn` key never reports itself: it
//! lights up next to a key that can only come with fn held ([`implies_fn`]).
//!
//! Two families of layouts exist ([`LayoutFamily`]): the Logitech MX Keys
//! Mini drawing ([`compact_us`]) and generic Windows keyboards ([`generic`]:
//! US, Latin American and Spanish). Generic layouts light their character
//! keys by scan code ([`sc`]), so a key lights in its physical place whatever
//! language Windows is typing in, and may carry a numeric keypad that is drawn
//! only once one has been seen ([`KeyboardLayout::numpad_start`]).
//! [`AUTO_ID`] picks one of them at run time ([`auto_layout`]).

pub mod compact_us;
pub mod generic;

use crate::config::{KeyLegends, NumpadMode, OverlayConfig};
use crate::events::KeyId;

/// Layout identifier that resolves at run time: the MX Keys Mini drawing when
/// that keyboard is found over HID++, otherwise the generic keyboard of the
/// active Windows keyboard layout (see [`auto_layout`]).
pub const AUTO_ID: &str = "auto";

/// Default layout identifier persisted in `config.toml`.
pub const DEFAULT_LAYOUT_ID: &str = AUTO_ID;

/// Which physical keyboard a layout draws. The chrome around the keys (logo,
/// legend choices) and the Logitech-only behavior follow it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutFamily {
    /// The Logitech MX Keys Mini: "logi" wordmark, traced top-row faces,
    /// dual Mac/Windows legends, `fn` deduced from the keys only it produces.
    MxKeysMini,
    /// A generic Windows keyboard: plain legends, no `fn` key, optional
    /// numeric keypad.
    Generic,
}

/// How far (in `1u`) the lower half of an ISO Enter starts right of its upper
/// half (see [`KeyStyle::IsoEnter`]).
pub const ISO_ENTER_NOTCH: f32 = 0.25;

/// Horizontal alignment for word-style key legends (`tab`, `shift`, `enter`, etc.).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

/// Direction of an arrow-cluster key icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrowDir {
    Left,
    Up,
    Down,
    Right,
}

/// Small vector icon drawn on function/media row keys so the renderer never
/// relies on optional emoji or symbol fonts being installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyIcon {
    /// Device-channel indicator (`1`, `2`, `3`) paired with a small screen glyph.
    EasySwitch,
    /// Backlight dimmer (`F4`).
    BacklightDown,
    /// Backlight brighter (`F5`).
    BacklightUp,
    /// Voice dictation (`F6`).
    Dictation,
    /// Emoji picker smiley (`F7`).
    Emoji,
    /// Screen snip / capture frame (`F8`).
    Capture,
    /// Microphone mute (`F9`).
    MicMute,
    /// Media play / pause (`F10`).
    PlayPause,
    /// Audio mute (`F11`).
    VolumeMute,
    /// Audio volume down (`F12`).
    VolumeDown,
    /// Audio volume up (`ins`).
    VolumeUp,
}

/// Modifier symbol drawn as a vector icon (the fonts KeyCast loads don't
/// reliably carry `⌃`, `⌥` or `⌘`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModSymbol {
    /// `⌃` control.
    Control,
    /// `⌥` option.
    Option,
    /// `⌘` command.
    Command,
}

/// Legend that replaces a key's default one under a given [`KeyLegends`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegendFace {
    /// Different word in the key's usual position (`delete`, `return`).
    Word(&'static str),
    /// Windows logo.
    WinLogo,
    /// Mac style: symbol above a small word (`⌘` over `command`).
    Stacked { sym: ModSymbol, word: &'static str },
    /// Printed dual legend: Mac symbol and word on the left, Windows word on
    /// the right, split by a thin line (`⌥ opt | start`).
    Split {
        sym: ModSymbol,
        left: &'static str,
        right: &'static str,
    },
}

/// The legend `key` shows under `legends`, or `None` to keep its default
/// legend. Keys are recognized by the virtual key they light up for, so this
/// works for any layout that maps the same modifiers.
pub fn legend_face(family: LayoutFamily, key: &KeyDef, legends: KeyLegends) -> Option<LegendFace> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        VK_BACK, VK_LCONTROL, VK_LMENU, VK_LWIN, VK_RCONTROL, VK_RETURN, VK_RMENU, VK_RWIN,
    };
    // Only virtual-key codes name a key here: a scan-code id (`sc`) whose
    // low bits look like one (key 7 is `sc(0x08)`, VK_BACK's number) must not.
    let code = u16::try_from(key.codes.first()?.0).ok()?;
    if family == LayoutFamily::Generic {
        // A Windows keyboard: its own printed words, the Windows logo on
        // the Win keys, and with Mac legends the names a Mac gives these
        // keys (Win = command, Alt and AltGr = option).
        return match (legends, code) {
            (KeyLegends::Mac, VK_LCONTROL | VK_RCONTROL) => Some(LegendFace::Stacked {
                sym: ModSymbol::Control,
                word: "control",
            }),
            (KeyLegends::Mac, VK_LWIN | VK_RWIN) => Some(LegendFace::Stacked {
                sym: ModSymbol::Command,
                word: "command",
            }),
            (KeyLegends::Mac, VK_LMENU | VK_RMENU) => Some(LegendFace::Stacked {
                sym: ModSymbol::Option,
                word: "option",
            }),
            (KeyLegends::Mac, VK_BACK) => Some(LegendFace::Word("delete")),
            (KeyLegends::Mac, VK_RETURN) => Some(LegendFace::Word("return")),
            (KeyLegends::Mac, _) => None,
            (_, VK_LWIN | VK_RWIN) => Some(LegendFace::WinLogo),
            _ => None,
        };
    }
    match legends {
        KeyLegends::Windows => (code == VK_LWIN).then_some(LegendFace::WinLogo),
        KeyLegends::Mac => match code {
            VK_LCONTROL => Some(LegendFace::Stacked {
                sym: ModSymbol::Control,
                word: "control",
            }),
            VK_LWIN | VK_RCONTROL => Some(LegendFace::Stacked {
                sym: ModSymbol::Option,
                word: "option",
            }),
            VK_LMENU | VK_RMENU => Some(LegendFace::Stacked {
                sym: ModSymbol::Command,
                word: "command",
            }),
            VK_BACK => Some(LegendFace::Word("delete")),
            VK_RETURN => Some(LegendFace::Word("return")),
            _ => None,
        },
        KeyLegends::Real => match code {
            VK_LWIN => Some(LegendFace::Split {
                sym: ModSymbol::Option,
                left: "opt",
                right: "start",
            }),
            VK_LMENU | VK_RMENU => Some(LegendFace::Split {
                sym: ModSymbol::Command,
                left: "cmd",
                right: "alt",
            }),
            VK_RCONTROL => Some(LegendFace::Split {
                sym: ModSymbol::Option,
                left: "opt",
                right: "ctrl",
            }),
            _ => None,
        },
    }
}

/// Visual category of a physical keycap on the keyboard deck.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyStyle {
    /// Top function/media row key: centered icon or `primary` label, plus an
    /// optional small `secondary` sub-legend (`"F1"`..`"F12"`, `"ins"`) in the
    /// bottom-right corner.
    FnRow { icon: Option<KeyIcon> },
    /// Standard `1u` letter key with a circular concave finger dish and
    /// optional tactile homing bar (`F` and `J`).
    Alpha { homing: bool },
    /// Dual-legend key with `secondary` (shifted symbol) above `primary`.
    DualSymbol { dish: bool },
    /// Word legend (`tab`, `caps lock`, `shift`, `enter`, `ctrl`, `backspace`).
    /// A `\n` in `primary` splits it over two centered lines (`Re\nPág`).
    /// `led_dot` draws the lock-light dot in the corner; which lock it shows
    /// follows the key's code (Caps, Num or Scroll Lock).
    Word { align: TextAlign, led_dot: bool },
    /// Blank spacebar keycap.
    Space,
    /// Half-height arrow key with a filled directional triangle.
    Arrow { dir: ArrowDir },
    /// ISO "L" Enter over two rows. The key's rect covers both rows; the
    /// lower row starts [`ISO_ENTER_NOTCH`] further right, leaving room for
    /// the key beside it. The `primary` legend sits in the upper part.
    IsoEnter,
}

/// Definition of a single physical key inside a [`KeyboardLayout`].
#[derive(Debug, Clone, Copy)]
pub struct KeyDef {
    /// Horizontal offset from the left edge of the key matrix, in `1u` units.
    pub x: f32,
    /// Vertical offset from the top edge of the key matrix, in `1u` units.
    pub y: f32,
    /// Key pitch width in `1u` units.
    pub w: f32,
    /// Key pitch height in `1u` units.
    pub h: f32,
    /// Main legend text (e.g. `"A"`, `"1"`, `"shift"`, `"esc"`).
    pub primary: &'static str,
    /// Optional secondary legend: shifted symbol (`"!"`, `"~"`, `"?"`) or
    /// function-row sub-legend (`"F4"`, `"F10"`, `"ins"`).
    pub secondary: Option<&'static str>,
    /// Optional third legend printed at the bottom right: the character the
    /// key types with AltGr on Latin American and Spanish keyboards (`@`, `€`).
    pub alt_gr: Option<&'static str>,
    /// Normalized [`KeyId`]s that illuminate this key. Empty (`&[]`) marks the
    /// key as firmware-only / never illuminable (drawn attenuated).
    pub codes: &'static [KeyId],
    /// Visual presentation of the keycap surface and legends.
    pub style: KeyStyle,
}

impl KeyDef {
    /// Whether this key can ever light up. Keys with empty `codes` return
    /// `false`.
    pub const fn is_illuminable(&self) -> bool {
        !self.codes.is_empty()
    }

    /// The rectangles (`x, y, w, h` in `1u`) the key covers: one for ordinary
    /// keys, the upper and lower parts for an ISO Enter.
    #[cfg(test)]
    pub fn rects(&self) -> Vec<(f32, f32, f32, f32)> {
        match self.style {
            KeyStyle::IsoEnter => {
                let half = self.h * 0.5;
                vec![
                    (self.x, self.y, self.w, half),
                    (
                        self.x + ISO_ENTER_NOTCH,
                        self.y + half,
                        self.w - ISO_ENTER_NOTCH,
                        half,
                    ),
                ]
            }
            _ => vec![(self.x, self.y, self.w, self.h)],
        }
    }
}

/// Complete physical description of a keyboard layout.
#[derive(Debug, Clone, Copy)]
pub struct KeyboardLayout {
    /// Stable internal identifier stored in `config.toml` (e.g. `"compact-us"`).
    pub id: &'static str,
    /// Localized display name shown in the Settings UI.
    pub display_name: &'static str,
    /// Which keyboard this is; see [`LayoutFamily`].
    pub family: LayoutFamily,
    /// Total horizontal span of the key matrix in `1u` units, numeric keypad
    /// included when the layout has one.
    pub width_u: f32,
    /// Horizontal span without the numeric keypad (equal to `width_u` when
    /// the layout has none).
    pub tkl_width_u: f32,
    /// Total vertical span of the key matrix in `1u` units.
    pub height_u: f32,
    /// Static list of all keys in row-major order; numeric keypad keys, if
    /// any, come last, from `numpad_start` on.
    pub keys: &'static [KeyDef],
    /// Index in `keys` of the first numeric keypad key, or `None` when the
    /// layout has no keypad.
    pub numpad_start: Option<usize>,
}

impl KeyboardLayout {
    /// Find the index of the key illuminated by `code`, or `None` if `code`
    /// is unmapped or belongs to a non-illuminable firmware key.
    pub fn key_index_for_code(&self, code: KeyId) -> Option<usize> {
        self.keys.iter().position(|k| k.codes.contains(&code))
    }

    /// The key a keystroke lights: by its physical position (`phys`, from
    /// [`phys_id`]) when the layout maps it, otherwise by its virtual key.
    /// The Ctrl Windows adds to AltGr lights nothing ([`MADE_UP_KEY`]).
    pub fn key_index_for_event(&self, vk_id: KeyId, phys: Option<KeyId>) -> Option<usize> {
        if phys == Some(MADE_UP_KEY) {
            return None;
        }
        phys.and_then(|p| self.key_index_for_code(p))
            .or_else(|| self.key_index_for_code(vk_id))
    }

    /// Whether the layout has a numeric keypad (drawn or not).
    pub fn has_numpad(&self) -> bool {
        self.numpad_start.is_some()
    }

    /// Whether `keys[index]` belongs to the numeric keypad.
    pub fn is_numpad_key(&self, index: usize) -> bool {
        self.numpad_start.is_some_and(|start| index >= start)
    }

    /// The keys drawn: all of them, or all but the numeric keypad.
    pub fn visible_keys(&self, numpad: bool) -> &'static [KeyDef] {
        match self.numpad_start {
            Some(start) if !numpad => &self.keys[..start],
            _ => self.keys,
        }
    }

    /// Width of the drawn key matrix in `1u`, with or without the keypad.
    pub fn matrix_width_u(&self, numpad: bool) -> f32 {
        if numpad && self.has_numpad() {
            self.width_u
        } else {
            self.tkl_width_u
        }
    }
}

/// Helper to build a normalized [`KeyId`] for a standard Win32 virtual-key code
/// in `const` / `static` key tables.
pub const fn vk(code: u16) -> KeyId {
    (code as u32, 0)
}

/// Namespace of the [`KeyId`]s that name a key by its scan code.
const SCAN_BASE: u32 = 0x2_0000;
/// Marks an extended (`E0`-prefixed) scan code inside [`SCAN_BASE`] ids.
const SCAN_EXTENDED: u32 = 0xE000;

/// [`KeyId`] of the key with scan code `scan` (no `E0` prefix): its physical
/// place, whatever character the active Windows layout gives it.
pub const fn sc(scan: u16) -> KeyId {
    (SCAN_BASE | scan as u32, 0)
}

/// [`KeyId`] of the extended key with scan code `E0 scan`, e.g. the keypad
/// Enter (`E0 1C`) as opposed to the main Enter (`1C`).
pub const fn sc_e(scan: u16) -> KeyId {
    (SCAN_BASE | SCAN_EXTENDED | scan as u32, 0)
}

/// Physical [`KeyId`] of the key events Windows makes up itself, marked by
/// the `0x200` bit in the scan code: the Left Ctrl it sends along with AltGr
/// (`0x21D`) and the Shift it lifts around keypad keys (`0x22A`). No key was
/// pressed for them, so they light none.
pub const MADE_UP_KEY: KeyId = (SCAN_BASE | 0x21D, 0);

/// Physical [`KeyId`] of a keystroke from its hook scan code and extended
/// flag, or `None` when there is no scan code (synthetic input).
pub fn phys_id(scan: u32, extended: bool) -> Option<KeyId> {
    if scan & 0x200 != 0 {
        return Some(MADE_UP_KEY);
    }
    let scan = scan & 0xFF;
    if scan == 0 {
        return None;
    }
    let ext = if extended { SCAN_EXTENDED } else { 0 };
    Some((SCAN_BASE | ext | scan, 0))
}

/// Whether a keystroke shows the keyboard has a numeric keypad: a keypad
/// digit or operator, or the keypad Enter. (Num Lock and the keypad keys
/// acting as navigation keys don't count: laptops and software send those
/// too.)
pub fn is_numpad_keystroke(vk_code: u32, phys: Option<KeyId>) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        VK_ADD, VK_DECIMAL, VK_DIVIDE, VK_MULTIPLY, VK_NUMPAD0, VK_NUMPAD9, VK_SUBTRACT,
    };
    (u32::from(VK_NUMPAD0)..=u32::from(VK_NUMPAD9)).contains(&vk_code)
        || [VK_MULTIPLY, VK_ADD, VK_SUBTRACT, VK_DECIMAL, VK_DIVIDE]
            .iter()
            .any(|&v| u32::from(v) == vk_code)
        || phys == Some(sc_e(0x1C))
}

/// [`KeyId`] that lights the `fn` key. Nothing sends it: the overlay lights fn
/// next to a key whose code shows fn was held (see [`implies_fn`]).
pub const FN_KEY: KeyId = (0x1_0000, 0);

/// [`KeyId`] of a top-row key (column `col`, 0 = esc) that the keyboard
/// reports held over HID++: keys Logi Options+ handles itself, which Windows
/// never sees.
pub const fn hidpp_key(col: u32) -> KeyId {
    (0x1_0100 + col, 0)
}

/// Whether `code` can only come from the MX Keys Mini with fn held, given its
/// fn lock (`f_keys_standard`: F1–F12 send F-keys without fn). The keyboard
/// never reports fn itself, so this is how it lights up.
pub fn implies_fn(code: KeyId, f_keys_standard: Option<bool>) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        VK_END, VK_F1, VK_F12, VK_HOME, VK_INSERT, VK_MEDIA_PLAY_PAUSE, VK_NEXT, VK_PRIOR,
        VK_VOLUME_DOWN, VK_VOLUME_MUTE,
    };
    let c = code.0;
    let is = |keys: &[u16]| keys.iter().any(|&k| u32::from(k) == c);
    if is(&[VK_HOME, VK_END, VK_PRIOR, VK_NEXT, VK_INSERT]) || code == hidpp_key(0) {
        // fn + arrows and fn + vol+ (the Mini has no keys of their own), and
        // the fn lock toggle the keyboard reports for fn + esc.
        true
    } else if (u32::from(VK_F1)..=u32::from(VK_F12)).contains(&c) {
        // Plain F-keys need fn while the top row sends its special functions.
        f_keys_standard == Some(false)
    } else if is(&[VK_MEDIA_PLAY_PAUSE, VK_VOLUME_MUTE, VK_VOLUME_DOWN])
        || (hidpp_key(1).0..=hidpp_key(12).0).contains(&c)
    {
        // Special functions of F1–F12 need fn while the lock gives F-keys.
        f_keys_standard == Some(true)
    } else {
        false
    }
}

static LAYOUTS: &[&KeyboardLayout] = &[
    &generic::US,
    &generic::ES_LA,
    &generic::ES,
    &compact_us::LAYOUT,
];

/// All built-in keyboard layouts, in Settings UI display order.
pub fn available() -> &'static [&'static KeyboardLayout] {
    LAYOUTS
}

/// Look up a keyboard layout by its config identifier.
pub fn by_id(id: &str) -> Option<&'static KeyboardLayout> {
    LAYOUTS.iter().copied().find(|l| l.id == id)
}

/// Layout used when nothing else is known: the generic US keyboard.
pub fn default_layout() -> &'static KeyboardLayout {
    &generic::US
}

/// The Logitech MX Keys Mini drawing.
pub fn mx_keys_mini() -> &'static KeyboardLayout {
    &compact_us::LAYOUT
}

/// Resolve a fixed layout id, falling back to [`default_layout`] for an
/// unknown one (and for [`AUTO_ID`], which only [`resolve_config`] resolves).
pub fn resolve(id: &str) -> &'static KeyboardLayout {
    by_id(id).unwrap_or_else(default_layout)
}

/// The layout `cfg` shows: its fixed choice, or for [`AUTO_ID`] the layout
/// last picked automatically (`keyboard_auto_layout`, kept up to date by the
/// overlay with [`auto_layout`]).
pub fn resolve_config(cfg: &OverlayConfig) -> &'static KeyboardLayout {
    if cfg.keyboard_layout == AUTO_ID {
        resolve(&cfg.keyboard_auto_layout)
    } else {
        resolve(&cfg.keyboard_layout)
    }
}

/// Whether `layout`'s numeric keypad is drawn under `cfg`: never without one,
/// always or never when forced, and in automatic mode once one was used.
pub fn numpad_shown(cfg: &OverlayConfig, layout: &KeyboardLayout) -> bool {
    layout.has_numpad()
        && match cfg.keyboard_numpad {
            NumpadMode::Auto => cfg.keyboard_numpad_detected,
            NumpadMode::Show => true,
            NumpadMode::Hide => false,
        }
}

/// The layout [`AUTO_ID`] stands for: the MX Keys Mini drawing when that
/// keyboard was found over HID++, otherwise the generic keyboard of the active
/// Windows keyboard layout `klid` (see [`generic_for_klid`]).
pub fn auto_layout(mx_keys_mini_found: bool, klid: u16) -> &'static KeyboardLayout {
    if mx_keys_mini_found {
        mx_keys_mini()
    } else {
        generic_for_klid(klid)
    }
}

/// The generic keyboard for a Windows keyboard layout id (the high word of an
/// `HKL`, e.g. `0x0409` US, `0x080A` Latin American, `0x040A`/`0x0C0A`
/// Spanish). Any other Spanish layout gets the Latin American keyboard; every
/// other language the US one.
pub fn generic_for_klid(klid: u16) -> &'static KeyboardLayout {
    const LANG_SPANISH: u16 = 0x0A;
    match klid {
        0x040A | 0x0C0A => &generic::ES,
        k if k & 0x03FF == LANG_SPANISH => &generic::ES_LA,
        _ => &generic::US,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

    #[test]
    fn legend_faces_follow_the_selected_legends() {
        let l = mx_keys_mini();
        let key = |code| &l.keys[l.key_index_for_code(vk(code)).unwrap()];

        // Windows: logo on the start key, other keys keep their legend.
        assert_eq!(
            legend_face(LayoutFamily::MxKeysMini, key(VK_LWIN), KeyLegends::Windows),
            Some(LegendFace::WinLogo)
        );
        assert_eq!(
            legend_face(LayoutFamily::MxKeysMini, key(VK_LMENU), KeyLegends::Windows),
            None
        );
        assert_eq!(
            legend_face(LayoutFamily::MxKeysMini, key(VK_BACK), KeyLegends::Windows),
            None
        );

        // Mac: names follow the printed Mac legend of each key.
        assert_eq!(
            legend_face(LayoutFamily::MxKeysMini, key(VK_LMENU), KeyLegends::Mac),
            Some(LegendFace::Stacked {
                sym: ModSymbol::Command,
                word: "command"
            })
        );
        assert_eq!(
            legend_face(LayoutFamily::MxKeysMini, key(VK_LWIN), KeyLegends::Mac),
            Some(LegendFace::Stacked {
                sym: ModSymbol::Option,
                word: "option"
            })
        );
        assert_eq!(
            legend_face(LayoutFamily::MxKeysMini, key(VK_BACK), KeyLegends::Mac),
            Some(LegendFace::Word("delete"))
        );
        assert_eq!(
            legend_face(LayoutFamily::MxKeysMini, key(VK_RETURN), KeyLegends::Mac),
            Some(LegendFace::Word("return"))
        );

        // Real: the dual legends printed on the keycaps.
        assert_eq!(
            legend_face(LayoutFamily::MxKeysMini, key(VK_LWIN), KeyLegends::Real),
            Some(LegendFace::Split {
                sym: ModSymbol::Option,
                left: "opt",
                right: "start"
            })
        );
        assert_eq!(
            legend_face(LayoutFamily::MxKeysMini, key(VK_RCONTROL), KeyLegends::Real),
            Some(LegendFace::Split {
                sym: ModSymbol::Option,
                left: "opt",
                right: "ctrl"
            })
        );
        assert_eq!(
            legend_face(LayoutFamily::MxKeysMini, key(VK_LCONTROL), KeyLegends::Real),
            None
        );
        assert_eq!(
            legend_face(LayoutFamily::MxKeysMini, key(0x41), KeyLegends::Mac),
            None
        );
    }

    #[test]
    fn registry_resolves_compact_us_and_falls_back_for_unknown() {
        assert!(!available().is_empty());
        let l = by_id("compact-us").expect("compact-us must be registered");
        assert_eq!(l.id, "compact-us");
        assert!(!l.display_name.to_lowercase().contains("logitech"));
        assert!(!l.display_name.to_lowercase().contains("logi "));
        assert_eq!(resolve("does-not-exist").id, default_layout().id);
        assert_eq!(resolve(AUTO_ID).id, default_layout().id);
    }

    #[test]
    fn left_and_right_modifiers_map_to_distinct_keys() {
        let l = mx_keys_mini();

        let lshift = l.key_index_for_code(vk(VK_LSHIFT)).expect("LSHIFT");
        let rshift = l.key_index_for_code(vk(VK_RSHIFT)).expect("RSHIFT");
        assert_ne!(lshift, rshift);
        assert_eq!(l.keys[lshift].primary, "shift");
        assert_eq!(l.keys[rshift].primary, "shift");
        assert!(l.keys[lshift].x < l.keys[rshift].x);
        assert!(l.keys[rshift].w > l.keys[lshift].w);

        let lctrl = l.key_index_for_code(vk(VK_LCONTROL)).expect("LCONTROL");
        let rctrl = l.key_index_for_code(vk(VK_RCONTROL)).expect("RCONTROL");
        assert_ne!(lctrl, rctrl);
        assert!(l.keys[lctrl].x < l.keys[rctrl].x);

        let lalt = l.key_index_for_code(vk(VK_LMENU)).expect("LMENU");
        let ralt = l.key_index_for_code(vk(VK_RMENU)).expect("RMENU");
        assert_ne!(lalt, ralt);
        assert!(l.keys[lalt].x < l.keys[ralt].x);

        let lwin = l.key_index_for_code(vk(VK_LWIN)).expect("LWIN");
        assert_eq!(l.keys[lwin].primary, "start");
    }

    #[test]
    fn function_row_media_keys_match_both_f_key_and_media_vk() {
        let l = mx_keys_mini();

        let f10 = l.key_index_for_code(vk(VK_F10)).expect("VK_F10");
        let play = l
            .key_index_for_code(vk(VK_MEDIA_PLAY_PAUSE))
            .expect("VK_MEDIA_PLAY_PAUSE");
        assert_eq!(f10, play);
        assert_eq!(l.keys[f10].secondary, Some("F10"));

        let f11 = l.key_index_for_code(vk(VK_F11)).expect("VK_F11");
        let mute = l
            .key_index_for_code(vk(VK_VOLUME_MUTE))
            .expect("VK_VOLUME_MUTE");
        assert_eq!(f11, mute);
        assert_eq!(l.keys[f11].secondary, Some("F11"));

        let f12 = l.key_index_for_code(vk(VK_F12)).expect("VK_F12");
        let vdown = l
            .key_index_for_code(vk(VK_VOLUME_DOWN))
            .expect("VK_VOLUME_DOWN");
        assert_eq!(f12, vdown);
        assert_eq!(l.keys[f12].secondary, Some("F12"));

        let ins = l.key_index_for_code(vk(VK_INSERT)).expect("VK_INSERT");
        let vup = l
            .key_index_for_code(vk(VK_VOLUME_UP))
            .expect("VK_VOLUME_UP");
        assert_eq!(ins, vup);
        assert_eq!(l.keys[ins].secondary, Some("ins"));

        // F6..F9 map to VK_F6..VK_F9 for now.
        for (vk_code, label) in [(VK_F6, "F6"), (VK_F7, "F7"), (VK_F8, "F8"), (VK_F9, "F9")] {
            let idx = l.key_index_for_code(vk(vk_code)).expect(label);
            assert_eq!(l.keys[idx].secondary, Some(label));
        }
    }

    #[test]
    fn fn_lights_only_by_deduction_and_f1_to_f5_by_their_f_keys() {
        let l = mx_keys_mini();
        let fn_key = l
            .keys
            .iter()
            .position(|k| k.primary == "fn")
            .expect("fn key must exist in layout");
        assert_eq!(l.keys[fn_key].codes, &[FN_KEY]);
        assert_eq!(l.key_index_for_code(FN_KEY), Some(fn_key));

        for (col, sub) in ["F1", "F2", "F3", "F4", "F5"].into_iter().enumerate() {
            let k = l
                .keys
                .iter()
                .position(|k| k.secondary == Some(sub))
                .unwrap_or_else(|| panic!("{sub} key must exist in layout"));
            let f = vk(VK_F1 + col as u16);
            assert_eq!(l.key_index_for_code(f), Some(k), "{sub}");
            assert_eq!(l.key_index_for_code(hidpp_key(col as u32 + 1)), Some(k));
        }
        // The 0xFF hardware-key placeholder lights nothing.
        assert_eq!(l.key_index_for_code((0xFF, 0)), None);
        // fn + arrows light the arrow they were typed on.
        for (code, arrow) in [
            (VK_HOME, "\u{2190}"),
            (VK_END, "\u{2192}"),
            (VK_PRIOR, "\u{2191}"),
            (VK_NEXT, "\u{2193}"),
        ] {
            let i = l.key_index_for_code(vk(code)).expect("mapped");
            assert_eq!(l.keys[i].primary, arrow);
        }
    }

    #[test]
    fn fn_is_deduced_from_keys_only_fn_can_produce() {
        // Always: navigation the Mini only has on its fn layer.
        for code in [VK_HOME, VK_END, VK_PRIOR, VK_NEXT, VK_INSERT] {
            assert!(implies_fn(vk(code), None));
        }
        assert!(implies_fn(hidpp_key(0), None), "fn + esc toggle");
        // Never: ordinary keys, volume up (not fn-sensitive), esc.
        for code in [VK_LEFT, VK_VOLUME_UP, VK_ESCAPE, VK_DELETE] {
            for lock in [None, Some(true), Some(false)] {
                assert!(!implies_fn(vk(code), lock));
            }
        }
        // F-keys need fn only while the top row sends special functions...
        assert!(implies_fn(vk(VK_F10), Some(false)));
        assert!(!implies_fn(vk(VK_F10), Some(true)));
        assert!(!implies_fn(vk(VK_F10), None));
        // ...and special functions only while it sends F-keys.
        assert!(implies_fn(vk(VK_MEDIA_PLAY_PAUSE), Some(true)));
        assert!(!implies_fn(vk(VK_MEDIA_PLAY_PAUSE), Some(false)));
        assert!(implies_fn(hidpp_key(7), Some(true)));
        assert!(!implies_fn(hidpp_key(7), Some(false)));
        assert!(
            !implies_fn(hidpp_key(13), Some(true)),
            "vol+ is not fn-sensitive"
        );
    }

    #[test]
    fn every_layout_is_in_bounds_non_overlapping_and_unique_per_code() {
        let eps = 1e-4_f32;
        for l in available() {
            let rects: Vec<_> = l.keys.iter().map(|k| k.rects()).collect();
            for (i, a) in l.keys.iter().enumerate() {
                assert!(a.w > 0.0 && a.h > 0.0, "{}: key {i} has no size", l.id);
                assert!(
                    a.x >= -eps && a.y >= -eps,
                    "{}: key {i} ({}) has negative position",
                    l.id,
                    a.primary
                );
                assert!(
                    a.x + a.w <= l.width_u + eps && a.y + a.h <= l.height_u + eps,
                    "{}: key {i} ({}) exceeds layout bounds",
                    l.id,
                    a.primary
                );
                // Without the keypad, everything fits the narrower width.
                if !l.is_numpad_key(i) {
                    assert!(
                        a.x + a.w <= l.tkl_width_u + eps,
                        "{}: key {i} ({}) is past the TKL width",
                        l.id,
                        a.primary
                    );
                }
                for (j, b) in l.keys.iter().enumerate().skip(i + 1) {
                    for &(ax, ay, aw, ah) in &rects[i] {
                        for &(bx, by, bw, bh) in &rects[j] {
                            let overlap_x = ax.max(bx) < (ax + aw).min(bx + bw) - eps;
                            let overlap_y = ay.max(by) < (ay + ah).min(by + bh) - eps;
                            assert!(
                                !(overlap_x && overlap_y),
                                "{}: keys {i} ({}) and {j} ({}) overlap",
                                l.id,
                                a.primary,
                                b.primary
                            );
                        }
                    }
                    for code in a.codes {
                        assert!(
                            !b.codes.contains(code),
                            "{}: code {code:?} mapped to both key {i} and key {j}",
                            l.id
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn generic_keypads_start_where_declared() {
        for l in [&generic::US, &generic::ES_LA, &generic::ES] {
            let start = l.numpad_start.expect("generic layouts have a keypad");
            assert_eq!(l.keys.len() - start, 17, "{}: 17 keypad keys", l.id);
            assert!(
                l.keys[..start].iter().all(|k| k.x < l.tkl_width_u),
                "{}",
                l.id
            );
            assert!(
                l.keys[start..].iter().all(|k| k.x >= l.tkl_width_u),
                "{}",
                l.id
            );
            assert_eq!(l.visible_keys(false).len(), start);
            assert_eq!(l.visible_keys(true).len(), l.keys.len());
            assert_eq!(l.matrix_width_u(false), l.tkl_width_u);
            assert_eq!(l.matrix_width_u(true), l.width_u);
        }
        let mx = mx_keys_mini();
        assert!(!mx.has_numpad());
        assert_eq!(mx.visible_keys(true).len(), mx.keys.len());
        assert_eq!(mx.matrix_width_u(true), mx.width_u);
    }

    #[test]
    fn generic_keys_light_by_physical_position() {
        let ext = |scan| phys_id(scan, true);
        let base = |scan| phys_id(scan, false);
        for l in [&generic::US, &generic::ES_LA, &generic::ES] {
            let at = |vk_code: u16, phys| {
                l.key_index_for_event(vk(vk_code), phys)
                    .map(|i| l.keys[i].primary)
            };
            // The key right of L is ";" on US and "Ñ" on Spanish keyboards,
            // whatever VK the active Windows layout gives it.
            let semicolon = at(VK_OEM_3, base(0x27));
            if l.id == "generic-us" {
                assert_eq!(semicolon, Some(";"));
            } else {
                assert_eq!(semicolon, Some("Ñ"), "{}", l.id);
            }
            // Navigation keys (extended) vs their keypad twins (Num Lock off).
            let home = at(VK_HOME, ext(0x47)).unwrap();
            let kp7 = at(VK_HOME, base(0x47)).unwrap();
            assert_ne!(home, kp7, "{}", l.id);
            assert_eq!(kp7, "7");
            assert_eq!(at(VK_NUMPAD7, base(0x47)), Some("7"));
            // The keypad Enter is not the main one.
            let main_enter = l.key_index_for_event(vk(VK_RETURN), base(0x1C)).unwrap();
            let kp_enter = l.key_index_for_event(vk(VK_RETURN), ext(0x1C)).unwrap();
            assert_ne!(main_enter, kp_enter);
            assert!(l.is_numpad_key(kp_enter) && !l.is_numpad_key(main_enter));
            // Synthetic input (no scan code) still lights keys mapped by VK.
            assert!(l.key_index_for_event(vk(VK_LSHIFT), None).is_some());
            // The Ctrl that Windows sends with AltGr lights nothing.
            assert_eq!(
                l.key_index_for_event(vk(VK_LCONTROL), phys_id(0x21D, false)),
                None
            );
            assert!(l.key_index_for_event(vk(VK_LCONTROL), base(0x1D)).is_some());
        }
    }

    #[test]
    fn numpad_keystrokes_are_recognized() {
        assert!(is_numpad_keystroke(
            u32::from(VK_NUMPAD5),
            phys_id(0x4C, false)
        ));
        assert!(is_numpad_keystroke(u32::from(VK_ADD), phys_id(0x4E, false)));
        assert!(is_numpad_keystroke(
            u32::from(VK_RETURN),
            phys_id(0x1C, true)
        ));
        assert!(!is_numpad_keystroke(
            u32::from(VK_RETURN),
            phys_id(0x1C, false)
        ));
        assert!(!is_numpad_keystroke(
            u32::from(VK_HOME),
            phys_id(0x47, true)
        ));
        assert!(!is_numpad_keystroke(0x41, phys_id(0x1E, false)));
    }

    #[test]
    fn automatic_layout_follows_the_keyboard_and_windows_layout() {
        assert_eq!(generic_for_klid(0x0409).id, "generic-us");
        assert_eq!(generic_for_klid(0x0809).id, "generic-us");
        assert_eq!(generic_for_klid(0x080A).id, "generic-es-la");
        assert_eq!(generic_for_klid(0x040A).id, "generic-es");
        assert_eq!(generic_for_klid(0x0C0A).id, "generic-es");
        assert_eq!(generic_for_klid(0x2C0A).id, "generic-es-la"); // es-AR
        assert_eq!(auto_layout(true, 0x080A).id, "compact-us");
        assert_eq!(auto_layout(false, 0x080A).id, "generic-es-la");

        let mut cfg = OverlayConfig::default();
        assert_eq!(cfg.keyboard_layout, AUTO_ID);
        assert_eq!(resolve_config(&cfg).id, default_layout().id);
        cfg.keyboard_auto_layout = "generic-es".into();
        assert_eq!(resolve_config(&cfg).id, "generic-es");
        cfg.keyboard_layout = "compact-us".into();
        assert_eq!(resolve_config(&cfg).id, "compact-us");
    }

    #[test]
    fn numpad_shows_when_detected_or_forced() {
        let mut cfg = OverlayConfig::default();
        let us = &generic::US;
        assert!(!numpad_shown(&cfg, us));
        cfg.keyboard_numpad_detected = true;
        assert!(numpad_shown(&cfg, us));
        assert!(!numpad_shown(&cfg, mx_keys_mini()), "the MX has no keypad");
        cfg.keyboard_numpad = NumpadMode::Hide;
        assert!(!numpad_shown(&cfg, us));
        cfg.keyboard_numpad_detected = false;
        cfg.keyboard_numpad = NumpadMode::Show;
        assert!(numpad_shown(&cfg, us));
    }

    #[test]
    fn generic_legends_use_windows_keyboard_names() {
        let l = &generic::US;
        let key = |code| &l.keys[l.key_index_for_code(vk(code)).unwrap()];
        let g = LayoutFamily::Generic;
        assert_eq!(
            legend_face(g, key(VK_LWIN), KeyLegends::Windows),
            Some(LegendFace::WinLogo)
        );
        assert_eq!(
            legend_face(g, key(VK_RWIN), KeyLegends::Real),
            Some(LegendFace::WinLogo)
        );
        assert_eq!(legend_face(g, key(VK_LMENU), KeyLegends::Windows), None);
        assert_eq!(
            legend_face(g, key(VK_LWIN), KeyLegends::Mac),
            Some(LegendFace::Stacked {
                sym: ModSymbol::Command,
                word: "command"
            })
        );
        assert_eq!(
            legend_face(g, key(VK_LMENU), KeyLegends::Mac),
            Some(LegendFace::Stacked {
                sym: ModSymbol::Option,
                word: "option"
            })
        );
        // Keys named by scan code keep their legends, even when the scan code
        // has the number of a virtual key (7 = 0x08 = VK_BACK, 0x0D = VK_RETURN).
        for layout in [&generic::US, &generic::ES_LA, &generic::ES] {
            for scan in [0x08, 0x0D] {
                let k = &layout.keys[layout.key_index_for_code(sc(scan)).unwrap()];
                for legends in KeyLegends::ALL {
                    assert_eq!(legend_face(g, k, legends), None, "{} {scan:#x}", layout.id);
                }
            }
        }
    }
}
