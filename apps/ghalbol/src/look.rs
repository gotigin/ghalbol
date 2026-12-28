//! The colours of the app, once for a light and once for a dark device.
//!
//! The screens name a colour by what it is for, `look.ink` or `look.card`. When the device changes
//! between light and dark, the screens are read again with the other column. Colours that are the same
//! in both looks stay where they are used: white words on a blue button, the call page, an open photo,
//! the white frame a QR code needs.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};

use ghalbol_core::host;
use makepad_widgets::makepad_script::trap::NoTrap;
use makepad_widgets::*;

/// Name, in light, in dark; as red, green, blue and how opaque.
const COLORS: &[(&str, u32, u32)] = &[
    // Behind everything, and the bars.
    ("page", 0xEEF2F8FF, 0x0F1723FF),
    ("bar", 0xE4EAF3FF, 0x141E2CFF),
    ("chat", 0xECE5DDFF, 0x0A1019FF),
    // What lies on it: buttons, fields, lists, the other person's messages.
    ("card", 0xFFFFFFFF, 0x1C2738FF),
    ("hover", 0xDCE4F0FF, 0x2A384DFF),
    ("down", 0xC5D0DEFF, 0x36475FFF),
    ("line", 0xC5D0DEFF, 0x36475FFF),
    ("line_hover", 0x8A9BB0FF, 0x6B7F99FF),
    ("shade", 0x0B122014, 0xFFFFFF1A),
    // Words.
    ("ink", 0x0B1220FF, 0xE9EEF5FF),
    ("soft_deep", 0x3B4A5EFF, 0xC3CEDBFF),
    ("soft", 0x5A6B7DFF, 0xAAB8C8FF),
    ("faint", 0x7A8B9CFF, 0x8D9DB0FF),
    ("accent", 0x0183FBFF, 0x5AB0FFFF),
    ("link", 0x0160BCFF, 0x7CBDFFFF),
    ("brand_ink", 0x10236DFF, 0xA9BCFFFF),
    // The tab that is open, under white words.
    ("brand", 0x10236DFF, 0x3459C4FF),
    ("brand_down", 0x0C1C55FF, 0x2947A3FF),
    // Own messages, and whatever is chosen.
    ("mine", 0xD6E8FFFF, 0x1D4068FF),
    ("mine_hover", 0xBFD9FFFF, 0x264E7DFF),
    ("mine_down", 0xA8CBFFFF, 0x2F5D93FF),
    ("read", 0x34B7F1FF, 0x4FC6FBFF),
    ("failed", 0xD84315FF, 0xFF9E80FF),
    // A chat with something new in it.
    ("fresh", 0xE7F3FFFF, 0x172C45FF),
    ("fresh_mark", 0xC5E1F7FF, 0x25486EFF),
    // To stop or take away.
    ("stop", 0xC62828FF, 0xFF8F87FF),
    ("stop_line", 0xE8B4B0FF, 0x7A4545FF),
    ("stop_hover", 0xFDECEAFF, 0x3A262CFF),
    ("stop_down", 0xF8D7D4FF, 0x4B2D33FF),
    // Strips and notes with a colour of their own.
    ("day", 0xF7F3ECFF, 0x1C2738FF),
    ("told", 0xE8F4FDFF, 0x15293FFF),
    ("pinned", 0xF4F7FBFF, 0x182332FF),
    ("live", 0xE3F6EAFF, 0x12301FFF),
    ("live_ink", 0x14663AFF, 0x93E2B4FF),
    ("warn", 0xFFF3DCFF, 0x352A14FF),
    ("warn_line", 0xF0C27BFF, 0x7D6230FF),
    ("warn_ink", 0x8A5A00FF, 0xFFD48AFF),
    ("notice", 0x2B3A4EFF, 0x3D4F69FF),
    ("track", 0xB4C1D0FF, 0x51647EFF),
    ("played", 0x0B6FD6FF, 0x5AB0FFFF),
    ("divider", 0xDCE4EEFF, 0x141E2CFF),
    ("grip", 0x8595A8FF, 0x6B7F99FF),
    // How much white goes over the navy pictures beside the tabs.
    // The signs of a menu, by what the row does (`menu_row`).
    ("sign_reach", 0x0A8F5BFF, 0x4CCB94FF),
    ("sign_pass", 0x0176E0FF, 0x5AB0FFFF),
    ("sign_special", 0x7B4DD6FF, 0xB99AF8FF),
    ("sign_change", 0xC27200FF, 0xF2AE4EFF),
    ("sign_get", 0x0B8494FF, 0x4CC3D2FF),
    ("sign_warn", 0xD9540AFF, 0xFF9A5CFF),
];

/// The look the screens were read with.
static DARK: AtomicBool = AtomicBool::new(false);

thread_local! {
    static READ: Cell<bool> = const { Cell::new(false) };
}

fn rgba(role: &str, dark: bool) -> u32 {
    let found = COLORS.iter().find(|(name, ..)| *name == role);
    debug_assert!(found.is_some(), "no colour is named {role}");
    found.map_or(0x5A6B7DFF, |&(_, in_light, in_dark)| if dark { in_dark } else { in_light })
}

/// A colour for what is drawn from Rust. The screens write `look.` and the name.
pub(crate) fn color(role: &str) -> Vec4 {
    Vec4::from_u32(rgba(role, DARK.load(Ordering::Acquire)))
}

/// Gives the screens `mod.look`. They are read after it, at the start and after each change.
pub(crate) fn script_mod(vm: &mut ScriptVm) {
    #[cfg(target_os = "android")]
    install_android_context();
    // Only at the start of a window, which has a drawing thread of its own. A turned device has this read
    // again too, but then the screens keep their colours: `follow_device` sees to a new look.
    if !READ.replace(true) {
        DARK.store(host::dark_look(), Ordering::Release);
    }
    let dark = DARK.load(Ordering::Acquire);
    let look = vm.new_module(id!(look));
    for (name, ..) in COLORS {
        let color = ScriptValue::from_color(rgba(name, dark));
        vm.bx.heap.set_value(look, LiveId::from_str_with_intern(name, InternLiveId::Yes).into(), color, NoTrap);
    }
}

/// Has the screens read again once the device looks different.
pub(crate) fn follow_device(cx: &mut Cx) {
    let dark = host::dark_look();
    if DARK.swap(dark, Ordering::AcqRel) != dark {
        cx.request_style_reload();
    }
}

/// Android tells its settings only through the activity. False while there is none yet.
#[cfg(target_os = "android")]
pub(crate) fn install_android_context() -> bool {
    let vm = makepad_android_state::get_java_vm();
    let activity = makepad_android_state::get_activity();
    if vm.is_null() || activity.is_null() {
        return false;
    }
    host::install_android_context(vm.cast(), activity.cast());
    true
}

#[cfg(test)]
mod tests {
    use super::{COLORS, rgba};

    fn light_of(rgba: u32) -> f64 {
        let part = |shift: u32| {
            let c = f64::from((rgba >> shift) & 0xFF) / 255.0;
            if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * part(24) + 0.7152 * part(16) + 0.0722 * part(8)
    }

    fn contrast(a: u32, b: u32) -> f64 {
        let (a, b) = (light_of(a), light_of(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn words_can_be_read_in_both_looks() {
        let pairs: &[(&str, &[&str])] = &[
            ("ink", &["page", "bar", "chat", "card", "hover", "down", "mine", "mine_hover", "mine_down", "fresh", "told", "live"]),
            ("soft", &["page", "bar", "card", "day"]),
            ("soft_deep", &["card", "pinned"]),
            ("link", &["page", "card", "mine", "fresh", "fresh_mark"]),
            ("brand_ink", &["page"]),
            ("stop", &["page", "card", "stop_hover", "told"]),
            ("live_ink", &["live"]),
            ("warn_ink", &["warn"]),
        ];
        for dark in [false, true] {
            for (words, grounds) in pairs {
                for ground in *grounds {
                    let c = contrast(rgba(words, dark), rgba(ground, dark));
                    assert!(c >= 4.5, "{words} on {ground}, dark {dark}: {c:.2}");
                }
            }
            for ground in ["brand", "brand_down", "notice"] {
                assert!(contrast(0xFFFFFFFF, rgba(ground, dark)) >= 4.5, "white on {ground}, dark {dark}");
            }
        }
        // Times and hints are lighter on purpose; the dark look need not repeat what the light one lacks.
        for (words, ground) in [("faint", "card"), ("faint", "page"), ("faint", "chat"), ("read", "mine"), ("failed", "mine"), ("accent", "mine")] {
            let c = contrast(rgba(words, true), rgba(ground, true));
            assert!(c >= 4.5, "{words} on {ground}, dark: {c:.2}");
        }
        for (name, ..) in COLORS.iter().filter(|(name, ..)| name.starts_with("sign_")) {
            for dark in [false, true] {
                assert!(contrast(rgba(name, dark), rgba("card", dark)) >= 3.0, "{name}, dark {dark}");
            }
        }
    }

    #[test]
    fn the_screens_name_only_colours_there_are() {
        let screens = [
            include_str!("splash_faces.rs"),
            include_str!("splash_ui.rs"),
            include_str!("chat_helpers.rs"),
            include_str!("voice_bar.rs"),
            include_str!("link_text.rs"),
            include_str!("emoji_grid.rs"),
            include_str!("pane_divider.rs"),
        ];
        let mut named = 0;
        for screen in screens {
            // A role's own colour written out would stay as it is on a dark device.
            for line in screen.lines().filter(|line| line.contains("draw_text")) {
                let written = COLORS.iter().find(|(name, light, _)| {
                    !name.starts_with("sign_") && light >> 8 != 0xFFFFFF && light & 0xFF == 0xFF && line.contains(&format!("#{:06X}", light >> 8))
                });
                assert!(written.is_none(), "{} names no role: {}", line.trim(), written.map_or("", |w| w.0));
            }
            for part in screen.split("look.").skip(1) {
                let name: String = part.chars().take_while(|c| c.is_ascii_lowercase() || *c == '_').collect();
                assert!(COLORS.iter().any(|(known, ..)| *known == name), "no colour is named {name}");
                named += 1;
            }
        }
        assert!(named > 300);
    }
}
