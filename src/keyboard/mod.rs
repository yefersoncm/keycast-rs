//! Static keyboard layout definitions for Keyboard Mode.
//!
//! Each layout describes a physical keyboard in normalized pitch units
//! (`1.0u` = center-to-center pitch of a standard letter key) together with
//! primary/secondary legends, surface styling, and the normalized [`KeyId`]s
//! that illuminate each key. Keys with an empty `codes` slice are rendered in
//! a dimmed style and never light up. The `fn` key never reports itself: it
//! lights up next to a key that can only come with fn held ([`implies_fn`]).

pub mod compact_us;

use crate::config::KeyLegends;
use crate::events::KeyId;

/// Default layout identifier persisted in `config.toml`.
pub const DEFAULT_LAYOUT_ID: &str = compact_us::ID;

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
pub fn legend_face(key: &KeyDef, legends: KeyLegends) -> Option<LegendFace> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        VK_BACK, VK_LCONTROL, VK_LMENU, VK_LWIN, VK_RCONTROL, VK_RETURN, VK_RMENU,
    };
    let code = key.codes.first()?.0 as u16;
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
    Word { align: TextAlign, led_dot: bool },
    /// Blank spacebar keycap.
    Space,
    /// Half-height arrow key with a filled directional triangle.
    Arrow { dir: ArrowDir },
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
}

/// Complete physical description of a keyboard layout.
#[derive(Debug, Clone, Copy)]
pub struct KeyboardLayout {
    /// Stable internal identifier stored in `config.toml` (e.g. `"compact-us"`).
    pub id: &'static str,
    /// Localized display name shown in the Settings UI.
    pub display_name: &'static str,
    /// Total horizontal span of the key matrix in `1u` units.
    pub width_u: f32,
    /// Total vertical span of the key matrix in `1u` units.
    pub height_u: f32,
    /// Static list of all keys in row-major order.
    pub keys: &'static [KeyDef],
}

impl KeyboardLayout {
    /// Find the index of the key illuminated by `code`, or `None` if `code`
    /// is unmapped or belongs to a non-illuminable firmware key.
    pub fn key_index_for_code(&self, code: KeyId) -> Option<usize> {
        self.keys.iter().position(|k| k.codes.contains(&code))
    }
}

/// Helper to build a normalized [`KeyId`] for a standard Win32 virtual-key code
/// in `const` / `static` key tables.
pub const fn vk(code: u16) -> KeyId {
    (code as u32, 0)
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

static LAYOUTS: &[&KeyboardLayout] = &[&compact_us::LAYOUT];

/// All built-in keyboard layouts, in Settings UI display order.
pub fn available() -> &'static [&'static KeyboardLayout] {
    LAYOUTS
}

/// Look up a keyboard layout by its config identifier.
pub fn by_id(id: &str) -> Option<&'static KeyboardLayout> {
    LAYOUTS.iter().copied().find(|l| l.id == id)
}

/// Default layout (`"compact-us"`).
pub fn default_layout() -> &'static KeyboardLayout {
    &compact_us::LAYOUT
}

/// Resolve a configured layout id, falling back to [`default_layout`] when the
/// config names an unknown id.
pub fn resolve(id: &str) -> &'static KeyboardLayout {
    by_id(id).unwrap_or_else(default_layout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

    #[test]
    fn legend_faces_follow_the_selected_legends() {
        let l = default_layout();
        let key = |code| &l.keys[l.key_index_for_code(vk(code)).unwrap()];

        // Windows: logo on the start key, other keys keep their legend.
        assert_eq!(
            legend_face(key(VK_LWIN), KeyLegends::Windows),
            Some(LegendFace::WinLogo)
        );
        assert_eq!(legend_face(key(VK_LMENU), KeyLegends::Windows), None);
        assert_eq!(legend_face(key(VK_BACK), KeyLegends::Windows), None);

        // Mac: names follow the printed Mac legend of each key.
        assert_eq!(
            legend_face(key(VK_LMENU), KeyLegends::Mac),
            Some(LegendFace::Stacked {
                sym: ModSymbol::Command,
                word: "command"
            })
        );
        assert_eq!(
            legend_face(key(VK_LWIN), KeyLegends::Mac),
            Some(LegendFace::Stacked {
                sym: ModSymbol::Option,
                word: "option"
            })
        );
        assert_eq!(
            legend_face(key(VK_BACK), KeyLegends::Mac),
            Some(LegendFace::Word("delete"))
        );
        assert_eq!(
            legend_face(key(VK_RETURN), KeyLegends::Mac),
            Some(LegendFace::Word("return"))
        );

        // Real: the dual legends printed on the keycaps.
        assert_eq!(
            legend_face(key(VK_LWIN), KeyLegends::Real),
            Some(LegendFace::Split {
                sym: ModSymbol::Option,
                left: "opt",
                right: "start"
            })
        );
        assert_eq!(
            legend_face(key(VK_RCONTROL), KeyLegends::Real),
            Some(LegendFace::Split {
                sym: ModSymbol::Option,
                left: "opt",
                right: "ctrl"
            })
        );
        assert_eq!(legend_face(key(VK_LCONTROL), KeyLegends::Real), None);
        assert_eq!(legend_face(key(0x41), KeyLegends::Mac), None);
    }

    #[test]
    fn registry_resolves_compact_us_and_falls_back_for_unknown() {
        assert!(!available().is_empty());
        let l = by_id("compact-us").expect("compact-us must be registered");
        assert_eq!(l.id, "compact-us");
        assert!(!l.display_name.to_lowercase().contains("logitech"));
        assert!(!l.display_name.to_lowercase().contains("logi "));
        assert_eq!(resolve("does-not-exist").id, DEFAULT_LAYOUT_ID);
    }

    #[test]
    fn left_and_right_modifiers_map_to_distinct_keys() {
        let l = default_layout();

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
        let l = default_layout();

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
        let l = default_layout();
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
    fn compact_us_geometry_is_in_bounds_non_overlapping_and_unique_per_code() {
        let l = default_layout();
        let eps = 1e-4_f32;

        for (i, a) in l.keys.iter().enumerate() {
            assert!(a.w > 0.0 && a.h > 0.0, "key {i} has non-positive size");
            assert!(
                a.x >= -eps && a.y >= -eps,
                "key {i} ({}) has negative position",
                a.primary
            );
            assert!(
                a.x + a.w <= l.width_u + eps && a.y + a.h <= l.height_u + eps,
                "key {i} ({}) exceeds layout bounds",
                a.primary
            );

            for (j, b) in l.keys.iter().enumerate().skip(i + 1) {
                let overlap_x = a.x.max(b.x) < (a.x + a.w).min(b.x + b.w) - eps;
                let overlap_y = a.y.max(b.y) < (a.y + a.h).min(b.y + b.h) - eps;
                assert!(
                    !(overlap_x && overlap_y),
                    "keys {i} ({}) and {j} ({}) overlap",
                    a.primary,
                    b.primary
                );

                for code in a.codes {
                    assert!(
                        !b.codes.contains(code),
                        "code {code:?} mapped to both key {i} and key {j}"
                    );
                }
            }
        }
    }
}
