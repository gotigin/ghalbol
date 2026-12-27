//! Shared Splash faces registered on `mod.widgets` for the app UI script_mod.

use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*

    let look = mod.look
    use mod.widgets.*

    // Each face is a `let` here and is exported onto `mod.widgets` at the end
    // of this script. A face built on another face (`let IconBtn = Quiet{`)
    // needs the local name: `use mod.widgets.*` is read once, at the top, so
    // a name assigned to `mod.widgets` later in this script is not in scope.
    // Never wrap a face in `set_type_default()`: that call replaces the
    // default object of the whole widget type (every Button, every View).

    // Multi-script UI fonts: Makepad falls through FontFamily members when a
    // glyph is missing. Cover Indian scheduled scripts + major world scripts.
    // CJK (zh/ja/ko) comes from Makepad's LXGW WenKai; emoji from Noto Color.
    let WorldFonts = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/NotoSans-Regular.ttf") asc: -0.1 desc: 0.0}
        devanagari := FontMember{res: crate_resource("self:resources/fonts/NotoSansDevanagari-Regular.ttf") asc: 0.0 desc: 0.0}
        bengali := FontMember{res: crate_resource("self:resources/fonts/NotoSansBengali-Regular.ttf") asc: 0.0 desc: 0.0}
        tamil := FontMember{res: crate_resource("self:resources/fonts/NotoSansTamil-Regular.ttf") asc: 0.0 desc: 0.0}
        telugu := FontMember{res: crate_resource("self:resources/fonts/NotoSansTelugu-Regular.ttf") asc: 0.0 desc: 0.0}
        gujarati := FontMember{res: crate_resource("self:resources/fonts/NotoSansGujarati-Regular.ttf") asc: 0.0 desc: 0.0}
        kannada := FontMember{res: crate_resource("self:resources/fonts/NotoSansKannada-Regular.ttf") asc: 0.0 desc: 0.0}
        malayalam := FontMember{res: crate_resource("self:resources/fonts/NotoSansMalayalam-Regular.ttf") asc: 0.0 desc: 0.0}
        gurmukhi := FontMember{res: crate_resource("self:resources/fonts/NotoSansGurmukhi-Regular.ttf") asc: 0.0 desc: 0.0}
        odia := FontMember{res: crate_resource("self:resources/fonts/NotoSansOriya-Regular.ttf") asc: 0.0 desc: 0.0}
        arabic := FontMember{res: crate_resource("self:resources/fonts/NotoSansArabic-Regular.ttf") asc: 0.0 desc: 0.0}
        hebrew := FontMember{res: crate_resource("self:resources/fonts/NotoSansHebrew-Regular.ttf") asc: 0.0 desc: 0.0 weight: 400.0}
        thai := FontMember{res: crate_resource("self:resources/fonts/NotoSansThai-Regular.ttf") asc: 0.0 desc: 0.0}
        sinhala := FontMember{res: crate_resource("self:resources/fonts/NotoSansSinhala-Regular.ttf") asc: 0.0 desc: 0.0}
        myanmar := FontMember{res: crate_resource("self:resources/fonts/NotoSansMyanmar-Regular.ttf") asc: 0.0 desc: 0.0}
        khmer := FontMember{res: crate_resource("self:resources/fonts/NotoSansKhmer-Regular.ttf") asc: 0.0 desc: 0.0}
        lao := FontMember{res: crate_resource("self:resources/fonts/NotoSansLao-Regular.ttf") asc: 0.0 desc: 0.0}
        tibetan := FontMember{res: crate_resource("self:resources/fonts/NotoSansTibetan-Regular.ttf") asc: 0.0 desc: 0.0}
        ethiopic := FontMember{res: crate_resource("self:resources/fonts/NotoSansEthiopic-Regular.ttf") asc: 0.0 desc: 0.0}
        thaana := FontMember{res: crate_resource("self:resources/fonts/NotoSansThaana-Regular.ttf") asc: 0.0 desc: 0.0}
        georgian := FontMember{res: crate_resource("self:resources/fonts/NotoSansGeorgian-Regular.ttf") asc: 0.0 desc: 0.0}
        armenian := FontMember{res: crate_resource("self:resources/fonts/NotoSansArmenian-Regular.ttf") asc: 0.0 desc: 0.0}
        meetei := FontMember{res: crate_resource("self:resources/fonts/NotoSansMeeteiMayek-Regular.ttf") asc: 0.0 desc: 0.0}
        olchiki := FontMember{res: crate_resource("self:resources/fonts/NotoSansOlChiki-Regular.ttf") asc: 0.0 desc: 0.0}
        chinese := FontMember{res: crate_resource("makepad_widgets:resources/LXGWWenKaiRegular.ttf") asc: 0.0 desc: 0.0}
        // Before the icons, which have one-coloured shapes for many emoji.
        emoji := FontMember{res: crate_resource("makepad_widgets:resources/NotoColorEmoji.ttf") asc: 0.0 desc: 0.0}
        // Packaged via International + font_assets (not self: copy — that was
        // missing from the APK and made every toolbar glyph a box).
        icons := FontMember{res: crate_resource("makepad_widgets:resources/fa-solid-900.ttf") asc: 0.0 desc: 0.0}
    }
    let WorldFontsBold = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/NotoSans-Regular.ttf") asc: -0.1 desc: 0.0}
        devanagari := FontMember{res: crate_resource("self:resources/fonts/NotoSansDevanagari-Regular.ttf") asc: 0.0 desc: 0.0}
        bengali := FontMember{res: crate_resource("self:resources/fonts/NotoSansBengali-Regular.ttf") asc: 0.0 desc: 0.0}
        tamil := FontMember{res: crate_resource("self:resources/fonts/NotoSansTamil-Regular.ttf") asc: 0.0 desc: 0.0}
        telugu := FontMember{res: crate_resource("self:resources/fonts/NotoSansTelugu-Regular.ttf") asc: 0.0 desc: 0.0}
        gujarati := FontMember{res: crate_resource("self:resources/fonts/NotoSansGujarati-Regular.ttf") asc: 0.0 desc: 0.0}
        kannada := FontMember{res: crate_resource("self:resources/fonts/NotoSansKannada-Regular.ttf") asc: 0.0 desc: 0.0}
        malayalam := FontMember{res: crate_resource("self:resources/fonts/NotoSansMalayalam-Regular.ttf") asc: 0.0 desc: 0.0}
        gurmukhi := FontMember{res: crate_resource("self:resources/fonts/NotoSansGurmukhi-Regular.ttf") asc: 0.0 desc: 0.0}
        odia := FontMember{res: crate_resource("self:resources/fonts/NotoSansOriya-Regular.ttf") asc: 0.0 desc: 0.0}
        arabic := FontMember{res: crate_resource("self:resources/fonts/NotoSansArabic-Regular.ttf") asc: 0.0 desc: 0.0}
        hebrew := FontMember{res: crate_resource("self:resources/fonts/NotoSansHebrew-Regular.ttf") asc: 0.0 desc: 0.0 weight: 400.0}
        thai := FontMember{res: crate_resource("self:resources/fonts/NotoSansThai-Regular.ttf") asc: 0.0 desc: 0.0}
        sinhala := FontMember{res: crate_resource("self:resources/fonts/NotoSansSinhala-Regular.ttf") asc: 0.0 desc: 0.0}
        myanmar := FontMember{res: crate_resource("self:resources/fonts/NotoSansMyanmar-Regular.ttf") asc: 0.0 desc: 0.0}
        khmer := FontMember{res: crate_resource("self:resources/fonts/NotoSansKhmer-Regular.ttf") asc: 0.0 desc: 0.0}
        lao := FontMember{res: crate_resource("self:resources/fonts/NotoSansLao-Regular.ttf") asc: 0.0 desc: 0.0}
        tibetan := FontMember{res: crate_resource("self:resources/fonts/NotoSansTibetan-Regular.ttf") asc: 0.0 desc: 0.0}
        ethiopic := FontMember{res: crate_resource("self:resources/fonts/NotoSansEthiopic-Regular.ttf") asc: 0.0 desc: 0.0}
        thaana := FontMember{res: crate_resource("self:resources/fonts/NotoSansThaana-Regular.ttf") asc: 0.0 desc: 0.0}
        georgian := FontMember{res: crate_resource("self:resources/fonts/NotoSansGeorgian-Regular.ttf") asc: 0.0 desc: 0.0}
        armenian := FontMember{res: crate_resource("self:resources/fonts/NotoSansArmenian-Regular.ttf") asc: 0.0 desc: 0.0}
        meetei := FontMember{res: crate_resource("self:resources/fonts/NotoSansMeeteiMayek-Regular.ttf") asc: 0.0 desc: 0.0}
        olchiki := FontMember{res: crate_resource("self:resources/fonts/NotoSansOlChiki-Regular.ttf") asc: 0.0 desc: 0.0}
        chinese := FontMember{res: crate_resource("makepad_widgets:resources/LXGWWenKaiBold.ttf") asc: 0.0 desc: 0.0}
        emoji := FontMember{res: crate_resource("makepad_widgets:resources/NotoColorEmoji.ttf") asc: 0.0 desc: 0.0}
        icons := FontMember{res: crate_resource("makepad_widgets:resources/fa-solid-900.ttf") asc: 0.0 desc: 0.0}
    }
    mod.theme.font_regular.font_family = WorldFonts
    mod.theme.font_label.font_family = WorldFonts
    mod.theme.font_bold.font_family = WorldFontsBold
    mod.theme.font_italic.font_family = WorldFonts
    mod.theme.font_bold_italic.font_family = WorldFontsBold
    // Widget classes copy the theme face when they are defined, which is
    // before this script runs. Point the classes themselves at WorldFonts
    // so every label, button, and field falls through to the script fonts.
    mod.widgets.Label.draw_text.text_style.font_family = WorldFonts
    mod.widgets.LinkText.draw_text.text_style.font_family = WorldFonts
    mod.widgets.Button.draw_text.text_style.font_family = WorldFonts
    mod.widgets.TextInput.draw_text.text_style.font_family = WorldFonts
    mod.widgets.CallButton.draw_sign.text_style.font_family = WorldFonts
    mod.widgets.CallButton.draw_word.text_style.font_family = WorldFonts
    mod.widgets.VoiceBar.draw_sign.text_style.font_family = WorldFonts
    mod.widgets.VoiceBar.draw_time.text_style.font_family = WorldFonts
    mod.widgets.VoiceBar.draw_speed.text_style.font_family = WorldFonts
    mod.widgets.EmojiGrid.draw_text.text_style.font_family = WorldFonts
    mod.widgets.CallStage.draw_mark.text_style.font_family = WorldFonts
    mod.widgets.CallStage.draw_note.text_style.font_family = WorldFonts

    // Intent → face (same job → same look). Quiet/Go/Stop keep legacy names as
    // aliases for secondary / submit-primary / destroy so call sites stay stable.
    // Never promote a navigate/hub jump to filled primary — use HubDestBtn / MenuRow.
    // Palette: cool shell + electric blue CTAs + navy chrome (from app_icon.png).
    let Quiet = Button{
        width: Fit
        height: Fit
        padding: Inset{left: 20. right: 20. top: 14. bottom: 14.}
        margin: Inset{left: 0. right: 0. top: 0. bottom: 0.}
        align: Center
        label_walk: Walk{width: Fit, height: Fit, margin: Inset{left: 2. right: 2. top: 0. bottom: 0.}}
        grab_key_focus: false
        reset_hover_on_click: true
        draw_bg.border_size: 1.0
        draw_bg.border_radius: 10.0
        draw_bg.color: look.card
        draw_bg.color_hover: look.hover
        draw_bg.color_down: look.down
        draw_bg.color_focus: look.card
        // One even outline: the theme's second stop fades the bottom edge.
        draw_bg.border_color_2: vec4(-1.0, -1.0, -1.0, -1.0)
        draw_bg.border_color: look.line
        draw_bg.border_color_hover: look.line
        draw_bg.border_color_down: look.down
        draw_bg.border_color_focus: #0183FB
        draw_text.color: look.ink
        draw_text.color_hover: look.ink
        draw_text.color_down: look.ink
        draw_text.color_focus: look.ink
        draw_text.text_style.font_size: 13
    }
    let Go = Button{
        width: Fit
        height: Fit
        padding: Inset{left: 22. right: 22. top: 14. bottom: 14.}
        margin: Inset{left: 0. right: 0. top: 0. bottom: 0.}
        align: Center
        label_walk: Walk{width: Fit, height: Fit, margin: Inset{left: 2. right: 2. top: 0. bottom: 0.}}
        grab_key_focus: false
        reset_hover_on_click: true
        draw_bg.border_size: 1.0
        draw_bg.border_radius: 10.0
        draw_bg.color: #0183FB
        draw_bg.color_hover: #0170D8
        draw_bg.color_down: #015CB5
        draw_bg.color_focus: #0183FB
        // One even outline: the theme's second stop fades the bottom edge.
        draw_bg.border_color_2: vec4(-1.0, -1.0, -1.0, -1.0)
        draw_bg.border_color: #015CB5
        draw_bg.border_color_hover: #015CB5
        draw_bg.border_color_down: #015CB5
        draw_bg.border_color_focus: #015CB5
        draw_text.color: #FFFFFF
        draw_text.color_hover: #FFFFFF
        draw_text.color_down: #FFFFFF
        draw_text.color_focus: #FFFFFF
        draw_text.text_style.font_size: 13
    }
    let Stop = Button{
        width: Fit
        height: Fit
        padding: Inset{left: 20. right: 20. top: 14. bottom: 14.}
        margin: Inset{left: 0. right: 0. top: 0. bottom: 0.}
        align: Center
        label_walk: Walk{width: Fit, height: Fit, margin: Inset{left: 2. right: 2. top: 0. bottom: 0.}}
        grab_key_focus: false
        reset_hover_on_click: true
        draw_bg.border_size: 1.0
        draw_bg.border_radius: 10.0
        draw_bg.color: look.card
        draw_bg.color_hover: look.stop_hover
        draw_bg.color_down: look.stop_down
        draw_bg.color_focus: look.card
        // One even outline: the theme's second stop fades the bottom edge.
        draw_bg.border_color_2: vec4(-1.0, -1.0, -1.0, -1.0)
        draw_bg.border_color: look.stop_line
        draw_bg.border_color_hover: look.stop_line
        draw_bg.border_color_down: look.stop_line
        draw_bg.border_color_focus: look.stop
        draw_text.color: look.stop
        draw_text.color_hover: look.stop
        draw_text.color_down: look.stop
        draw_text.color_focus: look.stop
        draw_text.text_style.font_size: 13
    }
    // Full-width multi-word CTAs — wrap + center; never Chip/ellipsis.
    let StackPrimaryBtn = Go{
        width: Fill
        height: Fit
        flow: Right{wrap: true}
        align: Align{x: 0.5 y: 0.5}
        label_walk: Walk{width: Fit, height: Fit, margin: Inset{left: 4. right: 4. top: 0. bottom: 0.}}
        draw_text.max_lines: 4
        draw_text.text_overflow: Clip
    }
    let StackSecondaryBtn = Quiet{
        width: Fill
        height: Fit
        flow: Right{wrap: true}
        align: Align{x: 0.5 y: 0.5}
        label_walk: Walk{width: Fit, height: Fit, margin: Inset{left: 4. right: 4. top: 0. bottom: 0.}}
        draw_text.max_lines: 4
        draw_text.text_overflow: Clip
    }
    let StackStopBtn = Stop{
        width: Fill
        height: Fit
        flow: Right{wrap: true}
        align: Align{x: 0.5 y: 0.5}
        label_walk: Walk{width: Fit, height: Fit, margin: Inset{left: 4. right: 4. top: 0. bottom: 0.}}
        draw_text.max_lines: 4
        draw_text.text_overflow: Clip
    }
    let ActionStack = View{
        width: Fill
        height: Fit
        flow: Down
        spacing: 10
    }
    // Navigate elsewhere (hub destination) — never filled primary.
    // A page on the web, beside other text: no box, the colour says it can be tapped.
    let LinkBtn = Quiet{
        padding: Inset{left: 8. right: 8. top: 12. bottom: 12.}
        draw_bg.border_size: 0.0
        draw_bg.color: look.page
        draw_bg.color_focus: look.page
        draw_text.color: look.link
        draw_text.color_hover: look.link
        draw_text.color_down: look.link
    }
    let HubDestBtn = Quiet{
        width: Fill
        height: Fit
        padding: Inset{left: 20. right: 20. top: 16. bottom: 16.}
        margin: Inset{left: 0. right: 0. top: 0. bottom: 0.}
        // Without wrap the label never reaches its second line and is cut with "…".
        flow: Right{wrap: true}
        align: Align{x: 0 y: 0.5}
        label_walk: Walk{width: Fill, height: Fit, margin: Inset{left: 2. right: 2. top: 0. bottom: 0.}}
        draw_text.max_lines: 3
        draw_text.text_overflow: Ellipsis
        draw_text.text_style.font_size: 14
    }
    // One person of a list: the name opens the chat.
    let PersonBtn = Quiet{
        width: Fill
        align: Align{x: 0 y: 0.5}
        label_walk: Walk{width: Fill, height: Fit}
        draw_text.max_lines: 1
        draw_text.text_overflow: Ellipsis
    }
    let Switch = Toggle{
        width: Fill
        height: Fit
        padding: Inset{left: 4. right: 4. top: 12. bottom: 12.}
        // A long name goes on below instead of being cut off.
        flow: Right{wrap: true}
        align: Align{x: 0. y: 0.5}
        label_walk +: {width: Fill margin: Inset{left: 48. right: 2. top: 0. bottom: 0.}}
        draw_bg +: {
            size: 24.0
            border_size: 1.0
            border_radius: 12.0
            color: look.card
            color_focus: look.card
            color_active: #0183FB
            border_color: look.faint
            border_color_focus: #0183FB
            border_color_active: #015CB5
            mark_color: look.soft
            mark_color_active: #FFFFFF
        }
        draw_text +: {
            color: look.ink
            color_focus: look.ink
            color_active: look.ink
        }
        // Makepad's hover colours cover the "on" colour, so a switch just tapped looked off.
        animator +: {
            hover: {
                default: @off
                off: AnimatorState{
                    from: {all: Snap}
                    apply: {draw_bg: {down: 0.0, hover: 0.0} draw_text: {down: 0.0, hover: 0.0}}
                }
                on: AnimatorState{
                    from: {all: Snap}
                    apply: {draw_bg: {down: 0.0, hover: 0.0} draw_text: {down: 0.0, hover: 0.0}}
                }
                down: AnimatorState{
                    from: {all: Snap}
                    apply: {draw_bg: {down: 0.0, hover: 0.0} draw_text: {down: 0.0, hover: 0.0}}
                }
            }
        }
        draw_text.text_style.font_family: WorldFonts
        draw_text.text_style.font_size: 14
    }
    let Field = TextInput{
        width: Fill
        height: Fit
        padding: Inset{left: 16. right: 16. top: 13. bottom: 13.}
        margin: Inset{left: 0. right: 0. top: 0. bottom: 0.}
        draw_bg.border_size: 1.0
        draw_bg.border_radius: 22.0
        draw_bg.color: look.card
        draw_bg.color_hover: look.card
        draw_bg.color_focus: look.card
        draw_bg.color_down: look.card
        draw_bg.color_empty: look.card
        // One even outline: the theme's second stop fades the bottom edge.
        draw_bg.border_color_2: vec4(-1.0, -1.0, -1.0, -1.0)
        draw_bg.border_color: look.line
        draw_bg.border_color_hover: look.line_hover
        draw_bg.border_color_focus: #0183FB
        draw_bg.border_color_down: #0183FB
        draw_bg.border_color_empty: look.line
        draw_text.color: look.ink
        draw_text.color_hover: look.ink
        draw_text.color_focus: look.ink
        draw_text.color_down: look.ink
        draw_text.color_empty: look.faint
        draw_text.color_empty_hover: look.faint
        draw_text.color_empty_focus: look.faint
        draw_text.text_style.font_size: 15
        // Theme default caret is white — invisible on our white fields.
        draw_cursor.color: look.ink
        // Selection is drawn *over* glyphs — keep alpha so ink stays readable.
        draw_selection.color: #0183FB40
        draw_selection.color_hover: #0183FB55
        draw_selection.color_focus: #0183FB55
        draw_selection.color_down: #0183FB66
        blink_speed: 0.5
    }
    // Square Font Awesome toolbar control (WorldFonts falls through to FA).
    // grab_key_focus false — tapping next to the composer must not steal IME
    // focus (Android otherwise dismisses the keyboard mid-tap and drops the click).
    let IconBtn = Quiet{
        width: 44
        height: 44
        padding: Inset{left: 0. right: 0. top: 0. bottom: 0.}
        margin: Inset{left: 0. right: 0. top: 0. bottom: 0.}
        align: Center
        grab_key_focus: false
        draw_bg.border_radius: 22.0
        draw_text.text_style.font_size: 18
        draw_text.text_style.font_family: WorldFonts
    }
    // ✕ at the end of a field: empties it. It keeps the cursor in the field.
    let ClearBtn = IconBtn{
        text: "\u{f00d}"
        draw_bg.border_size: 0.0
        draw_bg.color: #00000000
        draw_text.text_style.font_size: 14
    }
    let IconGo = Go{
        width: 44
        height: 44
        padding: Inset{left: 0. right: 0. top: 0. bottom: 0.}
        margin: Inset{left: 0. right: 0. top: 0. bottom: 0.}
        align: Center
        grab_key_focus: false
        draw_bg.border_radius: 22.0
        draw_text.text_style.font_size: 18
        draw_text.text_style.font_family: WorldFonts
    }
    // Tool on the dark call screen.
    let CallTool = IconBtn{
        draw_bg.border_size: 0.0
        draw_bg.color: #FFFFFF26
        draw_bg.color_hover: #FFFFFF40
        draw_bg.color_down: #FFFFFF66
        draw_bg.color_focus: #FFFFFF26
        draw_text.color: #FFFFFF
        draw_text.color_hover: #FFFFFF
        draw_text.color_down: #FFFFFF
        draw_text.color_focus: #FFFFFF
        draw_text.text_style.font_size: 15
    }
    // Read-only selectable body text — Makepad Label is not selectable.
    // Looks like a Label; drag to select / copy. Override draw_text.color as needed.
    // empty_text must be "" — theme default is "Your text here".
    let Selectable = TextInput{
        width: Fill
        height: Fit
        is_read_only: true
        is_multiline: true
        empty_text: ""
        flow: Right{wrap: true}
        padding: Inset{left: 0. right: 0. top: 0. bottom: 0.}
        margin: Inset{left: 0. right: 0. top: 0. bottom: 0.}
        draw_bg.border_size: 0.0
        draw_bg.border_radius: 0.0
        draw_bg.color: #00000000
        draw_bg.color_hover: #00000000
        draw_bg.color_focus: #00000000
        draw_bg.color_down: #00000000
        draw_bg.color_empty: #00000000
        draw_bg.border_color: #00000000
        draw_bg.border_color_hover: #00000000
        draw_bg.border_color_focus: #00000000
        draw_bg.border_color_down: #00000000
        draw_bg.border_color_empty: #00000000
        draw_text.color: look.ink
        // A text to read looks the same whether or not it has the focus.
        draw_text +: {
            get_color: fn() { return self.color }
        }
        draw_text.text_style.font_size: 14
        draw_cursor.color: #00000000
        // Selection is drawn *over* glyphs — keep alpha so ink stays readable.
        draw_selection.color: #0183FB40
        draw_selection.color_hover: #0183FB55
        draw_selection.color_focus: #0183FB55
        draw_selection.color_down: #0183FB66
        blink_speed: 0.0
    }
    // A warning that must be readable in full: wraps the same way as the help texts around it.
    // Red on every light panel of the app (at least 4.5:1).
    let WarningText = Selectable{
        draw_text.color: look.stop
        draw_text.text_style.font_size: 13
    }
    // One way to keep a copy of the account: a white card.
    let CopyCard = RoundedView{
        width: Fill
        height: Fit
        flow: Down
        spacing: 12
        padding: Inset{left: 16. right: 16. top: 14. bottom: 16.}
        draw_bg.border_size: 0.0
        draw_bg.border_radius: 18.0
        draw_bg.color: look.card
    }
    // A question about it, and the answer.
    let CopyFact = View{
        width: Fill
        height: Fit
        flow: Down
        spacing: 2
        ask := Selectable{
            draw_text.color: look.soft
            draw_text.text_style.font_size: 11
        }
        answer := Selectable{
            draw_text.text_style.font_size: 13
        }
    }
    // Chat text bubble — Label in a rounded box. Deliberately NOT a TextInput:
    // a read-only TextInput takes key focus on the finger-down that starts a
    // scroll, which yanked focus (and the soft keyboard) off the composer and
    // left stray selections on bubbles. Use Bubble (button) for media rows.
    // Flutter: chip is content-sized (max ~280), not a full-width slab. Row
    // padding below provides the opposite-side gutter (out=left, in=right).
    // Labels only — never Selectable/TextInput (those steal IME focus from the composer).
    // Width follows the body label, which is bounded by the row it sits in
    // (Base.Line). A fixed 280 px cap ran off the right edge of a 320 px
    // phone and of the room column in a narrow split window.
    let TextBubble = RoundedView{
        width: Fit
        height: Fit
        flow: Down
        // The side its words start on: `x: 1.0` for a right-to-left message.
        align: Align{x: 0.0}
        spacing: 0
        padding: Inset{left: 12. right: 12. top: 8. bottom: 6.}
        margin: Inset{left: 0. right: 0. top: 2. bottom: 2.}
        draw_bg.border_size: 0.0
        draw_bg.border_radius: 12.0
        draw_bg.color: look.card
        // `max_lines` and `text_overflow` are Label's own fields: Label copies
        // them over `draw_text` on every draw, so `draw_text.max_lines` on a
        // Label does nothing. Without them a Fit{max} label is laid out on
        // one line and clipped at the bound — a long message showed only its
        // first few words.
        // What people wrote is never cut: 1000000 is more lines than a message has.
        // Labels break lines only in a wrapping flow.
        main := View{
            width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}
            height: Fit
            flow: Down
            spacing: 4
            // The message this one answers.
            quote := RoundedView{
                visible: false
                width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}
                height: Fit
                flow: Down
                spacing: 1
                margin: Inset{left: 0. right: 0. top: 2. bottom: 0.}
                padding: Inset{left: 10. right: 0. top: 5. bottom: 5.}
                draw_bg.border_size: 0.0
                draw_bg.border_radius: 7.0
                draw_bg.color: look.shade
                who := Label{
                    margin: Inset{left: 0. right: 10.}
                    width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}
                    text: ""
                    draw_text.color: look.link
                    draw_text.text_style.font_size: 12
                    max_lines: 1
                    text_overflow: Ellipsis
                }
                words := Label{
                    margin: Inset{left: 0. right: 10.}
                    width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}
                    flow: Right{wrap: true}
                    text: ""
                    draw_text.color: look.soft
                    draw_text.text_style.font_size: 13
                    max_lines: 2
                    text_overflow: Ellipsis
                }
            }
            // What it said before it was edited.
            earlier := RoundedView{
                visible: false
                width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}
                height: Fit
                margin: Inset{left: 0. right: 0. top: 2. bottom: 0.}
                padding: Inset{left: 10. right: 0. top: 5. bottom: 5.}
                draw_bg.border_size: 0.0
                draw_bg.border_radius: 7.0
                draw_bg.color: look.shade
                words := Label{
                    margin: Inset{left: 0. right: 10.}
                    width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}
                    flow: Right{wrap: true}
                    text: ""
                    draw_text.color: look.soft
                    draw_text.text_style.font_size: 13
                    max_lines: 1000000
                    text_overflow: Ellipsis
                }
            }
            body := LinkText{
                width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}
                text: ""
                draw_text.color: look.ink
                draw_text.text_style.font_size: 15
                max_lines: 1000000
                text_overflow: Ellipsis
            }
        }
        // The time sits at the end of the bubble.
        meta := mod.widgets.BubbleFoot{
            flow: Right
            spacing: 4
            align: Align{y: 0.5}
            caption := Label{
                width: Fit
                text: ""
                draw_text.color: look.faint
                draw_text.text_style.font_size: 11
                max_lines: 1
                text_overflow: Ellipsis
            }
            // Ticks use FA PUA: check + check-double are single glyphs. NotoSans
            // has no ✓, so "✓✓" fell through to two wide FA checks with a gap.
            tick := Label{
                width: Fit
                text: ""
                draw_text.color: look.faint
                draw_text.text_style.font_size: 12
                draw_text.text_style.font_family: WorldFonts
            }
        }
    }
    let Panel = SolidView{
        show_bg: true
        draw_bg.color: look.card
        width: Fill
        height: Fill
    }
    let Bar = SolidView{
        show_bg: true
        draw_bg.color: look.page
        width: Fill
        height: Fit
        flow: Right
        spacing: 10
        padding: Inset{left: 14. right: 14. top: 12. bottom: 12.}
        align: Align{y: 0.5}
    }
    // Side-rail peer — idle face. Selection is Overlay idle+active (Makepad Button
    // has no selected bit). Idle must NOT reuse active fill on hover/focus.
    let RailTab = Button{
        width: Fill
        height: Fit
        // Explicit, so `NavMarkSlot` can line its mark up with the label.
        margin: Inset{left: 0. right: 0. top: 4. bottom: 4.}
        padding: Inset{left: 40. right: 12. top: 12. bottom: 12.}
        align: Align{x: 0.0 y: 0.5}
        flow: Right{wrap: true}
        grab_key_focus: false
        reset_hover_on_click: true
        label_walk: Walk{width: Fill, height: Fit, margin: Inset{left: 0. right: 4.}}
        label_align: Align{x: 0.0 y: 0.5}
        icon_walk: Walk{width: 0. height: 0.}
        draw_bg.border_size: 0.0
        draw_bg.border_radius: 12.0
        draw_bg.color: #00000000
        draw_bg.color_hover: look.hover
        draw_bg.color_down: look.down
        draw_bg.color_focus: #00000000
        draw_bg.border_color: #00000000
        draw_text.color: look.soft
        draw_text.color_hover: look.ink
        draw_text.color_down: look.ink
        draw_text.color_focus: look.soft
        draw_text.max_lines: 2
        draw_text.text_overflow: Ellipsis
        draw_text.text_style.font_size: 13
    }
    let RailTabOn = Button{
        width: Fill
        height: Fit
        // Explicit, so `NavMarkSlot` can line its mark up with the label.
        margin: Inset{left: 0. right: 0. top: 4. bottom: 4.}
        padding: Inset{left: 40. right: 12. top: 12. bottom: 12.}
        align: Align{x: 0.0 y: 0.5}
        flow: Right{wrap: true}
        grab_key_focus: false
        reset_hover_on_click: true
        label_walk: Walk{width: Fill, height: Fit, margin: Inset{left: 0. right: 4.}}
        label_align: Align{x: 0.0 y: 0.5}
        icon_walk: Walk{width: 0. height: 0.}
        draw_bg.border_size: 0.0
        draw_bg.border_radius: 12.0
        draw_bg.color: look.brand
        draw_bg.color_hover: look.brand
        draw_bg.color_down: look.brand_down
        draw_bg.color_focus: look.brand
        draw_bg.border_color: look.brand
        draw_text.color: #FFFFFF
        draw_text.color_hover: #FFFFFF
        draw_text.color_down: #FFFFFF
        draw_text.color_focus: #FFFFFF
        draw_text.max_lines: 2
        draw_text.text_overflow: Ellipsis
        draw_text.text_style.font_size: 13
    }
    // Phone bottom peers (<720) — scrollable chips; same idle/active Overlay rule.
    // Phone bottom peers carry no mark, so the label is centred with even
    // padding. (They used the rail's 36 px mark gutter: labels sat off-centre
    // and only three of the four peers fitted a 360 px phone.)
    let NavChip = Button{
        width: Fit{min: FitBound.Abs(72.)}
        height: 56
        padding: Inset{left: 14. right: 14. top: 8. bottom: 8.}
        align: Align{x: 0.5 y: 0.5}
        grab_key_focus: false
        reset_hover_on_click: true
        label_walk: Walk{width: Fit, height: Fit, margin: Inset{left: 0. right: 0.}}
        icon_walk: Walk{width: 0. height: 0.}
        draw_bg.border_size: 0.0
        draw_bg.border_radius: 12.0
        draw_bg.color: #00000000
        draw_bg.color_hover: look.hover
        draw_bg.color_down: look.down
        draw_bg.color_focus: #00000000
        draw_bg.border_color: #00000000
        draw_text.color: look.soft
        draw_text.color_hover: look.ink
        draw_text.color_down: look.ink
        draw_text.color_focus: look.soft
        draw_text.text_style.font_size: 12
    }
    let NavChipOn = Button{
        width: Fit{min: FitBound.Abs(72.)}
        height: 56
        padding: Inset{left: 14. right: 14. top: 8. bottom: 8.}
        align: Align{x: 0.5 y: 0.5}
        grab_key_focus: false
        reset_hover_on_click: true
        label_walk: Walk{width: Fit, height: Fit, margin: Inset{left: 0. right: 0.}}
        icon_walk: Walk{width: 0. height: 0.}
        draw_bg.border_size: 0.0
        draw_bg.border_radius: 12.0
        draw_bg.color: look.brand
        draw_bg.color_hover: look.brand
        draw_bg.color_down: look.brand_down
        draw_bg.color_focus: look.brand
        draw_bg.border_color: look.brand
        draw_text.color: #FFFFFF
        draw_text.color_hover: #FFFFFF
        draw_text.color_down: #FFFFFF
        draw_text.color_focus: #FFFFFF
        draw_text.text_style.font_size: 12
    }
    // Rail mark. It sits in a `NavMarkSlot` laid over the tab (Overlay slot):
    // the slot's padding and align place it. `abs_pos` here is window space,
    // which put every mark outside its tab.
    let NavMark = Image{
        width: 22
        height: 22
        fit: ImageFit.Stretch
        // 1.0 while its tab is selected: the marks are navy, and so is the
        // selected tab, so they are lightened there (`paint_nav_tabs`), and all of them on a dark bar.
        draw_bg +: {
            lit: instance(0.0)
            wash: uniform(look.mark_wash)
            pixel: fn() {
                let color = self.get_color()
                return Pal.premul(vec4(mix(color.xyz, vec3(1.0, 1.0, 1.0), max(self.lit * 0.85, self.wash.w)), color.w * self.opacity))
            }
        }
    }
    let NavMarkSlot = View{
        width: Fit
        height: 42
        // Same top margin as RailTab, so the mark centres on a one-line label.
        margin: Inset{left: 0. right: 0. top: 4. bottom: 0.}
        align: Align{x: 0.0 y: 0.5}
        padding: Inset{left: 12. right: 0. top: 0. bottom: 0.}
    }
    // A message that the search found: whose chat, when, and the words around the hit.
    let FoundRow = RoundedView{
        width: Fill
        height: Fit
        flow: Down
        spacing: 2
        padding: Inset{left: 14. right: 14. top: 8. bottom: 8.}
        draw_bg.border_radius: 10.0
        draw_bg.border_size: 0.0
        draw_bg.color: look.card
        top := View{
            width: Fill
            height: Fit
            flow: Right
            spacing: 8
            align: Align{y: 0.5}
            title := Label{
                width: Fill
                padding: 0
                text: ""
                draw_text.color: look.ink
                draw_text.text_style.font_size: 14
                max_lines: 1
                text_overflow: Ellipsis
            }
            at := Label{
                width: Fit
                text: ""
                draw_text.color: look.faint
                draw_text.text_style.font_size: 11
            }
        }
        preview := Label{
            width: Fill
            padding: 0
            text: ""
            draw_text.color: look.soft
            draw_text.text_style.font_size: 13
            max_lines: 2
            text_overflow: Ellipsis
        }
    }
    // Hub roster row (Flutter `chat_hub_screen` chrome): avatar initial, title,
    // availability, preview, right-side "Unknown" chip + unread count badge.
    // No cursor / Button children — `roster_list.on_item_tap` owns the press so a
    // vertical drag scrolls the list and a plain tap opens the room (native feel).
    let RosterRow = RoundedView{
        width: Fill
        height: Fit
        flow: Right
        spacing: 12
        padding: Inset{left: 12. right: 12. top: 10. bottom: 10.}
        align: Align{y: 0.5}
        draw_bg.border_radius: 10.0
        draw_bg.border_size: 0.0
        draw_bg.color: look.card
        avatar := RoundedView{
            width: 44
            height: 44
            align: Center
            draw_bg.border_radius: 22.0
            draw_bg.border_size: 0.0
            draw_bg.color: look.mine
            initial := Label{
                text: "?"
                draw_text.color: look.accent
                draw_text.text_style.font_size: 17
            }
        }
        body := View{
            width: Fill
            height: Fit
            flow: Down
            spacing: 2
            title := Label{
                width: Fill
                text: ""
                draw_text.color: look.ink
                draw_text.text_style.font_size: 15
                max_lines: 1
                text_overflow: Ellipsis
            }
            status := Label{
                width: Fill
                text: ""
                draw_text.color: look.accent
                draw_text.text_style.font_size: 12
                max_lines: 1
                text_overflow: Ellipsis
            }
            preview := Label{
                width: Fill
                text: ""
                draw_text.color: look.faint
                draw_text.text_style.font_size: 13
                max_lines: 1
                text_overflow: Ellipsis
            }
        }
        side := View{
            width: Fit
            height: Fit
            flow: Down
            spacing: 6
            align: Align{x: 1.0}
            // New messages show no notice.
            muted := Label{
                visible: false
                text: "\u{f1f6}"
                draw_text.color: look.faint
                draw_text.text_style.font_size: 12
                draw_text.text_style.font_family: WorldFonts
            }
            chip := RoundedView{
                width: Fit
                height: Fit
                padding: Inset{left: 8. right: 8. top: 3. bottom: 3.}
                draw_bg.border_radius: 8.0
                draw_bg.border_size: 1.0
                draw_bg.border_color: look.warn_line
                draw_bg.color: look.warn
                label := Label{
                    text: "Unknown"
                    draw_text.color: look.warn_ink
                    draw_text.text_style.font_size: 11
                }
            }
            badge := RoundedView{
                width: Fit
                height: Fit
                padding: Inset{left: 7. right: 7. top: 2. bottom: 2.}
                draw_bg.border_radius: 10.0
                draw_bg.border_size: 0.0
                draw_bg.color: #0183FB
                count := Label{
                    text: ""
                    draw_text.color: #FFFFFF
                    draw_text.text_style.font_size: 11
                }
            }
        }
    }
    // A row of a menu with its sign where the words begin (`menu_row.rs`). A widget of its own, so
    // it takes over the faces of `Quiet`, the nearest first: a splat keeps what is there already.
    let MenuRow = mod.widgets.MenuRowBase{
        ..Quiet,
        ..mod.widgets.Button,
        ..mod.widgets.ButtonFlat,
        width: Fill
        height: Fit
        padding: Inset{left: 20. right: 20. top: 16. bottom: 16.}
        margin: Inset{left: 0. right: 0. top: 4. bottom: 4.}
        align: Align{x: 0 y: 0.5}
        flow: Right{wrap: true}
        label_walk: Walk{width: Fill, height: Fit}
        draw_text.max_lines: 3
        draw_text.text_overflow: Ellipsis
        draw_text.text_style.font_size: 14
        // Its colour comes from `sign_color`.
        draw_sign +: {
            text_style.font_family: WorldFonts
            text_style.font_size: 14
        }
    }
    // One that takes something away for good.
    let MenuRowStop = MenuRow{
        draw_text.color: look.stop
        draw_text.color_hover: look.stop
        draw_text.color_down: look.stop
        draw_text.color_focus: look.stop
    }
    // A photo with its time, in a thin frame.
    let PhotoBubble = RoundedView{
        width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}
        height: Fit
        flow: Down
        // The side its words start on: `x: 1.0` for right-to-left ones.
        align: Align{x: 0.0}
        spacing: 2
        padding: 4
        margin: Inset{left: 0. right: 0. top: 2. bottom: 2.}
        draw_bg.border_size: 0.0
        draw_bg.border_radius: 12.0
        draw_bg.color: look.card
        photo := mod.widgets.ChatPhoto{}
        // What was written below it.
        words := mod.widgets.PhotoWords{
            visible: false
            margin: Inset{left: 10. right: 10. top: 6. bottom: 2.}
            padding: 0
            flow: Right{wrap: true}
            text: ""
            draw_text.color: look.ink
            draw_text.text_style.font_size: 15
            max_lines: 1000000
        }
        meta := mod.widgets.BubbleFoot{
            width: Fit
            height: Fit
            flow: Right
            spacing: 4
            align: Align{y: 0.5}
            padding: Inset{left: 6. right: 6. top: 0. bottom: 2.}
            caption := Label{
                // How far a large photo is stays below the photo instead of widening the bubble.
                width: Fit{max: FitBound.Abs(240.)}
                flow: Right{wrap: true}
                text: ""
                draw_text.color: look.faint
                draw_text.text_style.font_size: 11
                max_lines: 3
            }
            tick := Label{
                width: Fit
                text: ""
                draw_text.color: look.faint
                draw_text.text_style.font_size: 12
                draw_text.text_style.font_family: WorldFonts
            }
        }
    }
    let VoiceBubble = RoundedView{
        width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}
        height: Fit
        flow: Down
        align: Align{x: 1.0}
        spacing: 0
        padding: Inset{left: 10. right: 8. top: 6. bottom: 6.}
        margin: Inset{left: 0. right: 0. top: 2. bottom: 2.}
        draw_bg.border_size: 0.0
        draw_bg.border_radius: 12.0
        draw_bg.color: look.card
        bar := mod.widgets.VoiceBar{}
        meta := View{
            width: Fit
            height: Fit
            flow: Right
            spacing: 4
            align: Align{y: 0.5}
            caption := Label{
                width: Fit{max: FitBound.Abs(220.)}
                text: ""
                draw_text.color: look.faint
                draw_text.text_style.font_size: 11
                max_lines: 1
                text_overflow: Ellipsis
            }
            tick := Label{
                width: Fit
                text: ""
                draw_text.color: look.faint
                draw_text.text_style.font_size: 12
                draw_text.text_style.font_family: WorldFonts
            }
        }
    }
    // What both people think of the message above; it touches that bubble.
    // Rows of `chat_log`. A render reuses the row drawn at the same place before, and what the new
    // one does not name keeps its old value: every kind of row names all of its layout.
    let ReactionRow = View{
        width: Fill
        height: Fit
        flow: Right
        align: Align{x: 0.0}
        margin: Inset{left: 0. right: 0. top: -22. bottom: 0.}
        padding: Inset{left: 18. right: 18. top: 0. bottom: 0.}
        chip := RoundedView{
            width: Fit
            height: Fit
            padding: Inset{left: 8. right: 8. top: 3. bottom: 3.}
            draw_bg.border_size: 1.0
            draw_bg.border_color: look.hover
            draw_bg.border_radius: 11.0
            draw_bg.color: look.card
            faces := Label{
                width: Fit
                text: ""
                draw_text.color: look.soft
                draw_text.text_style.font_size: 13
                draw_text.text_style.font_family: WorldFonts
                max_lines: 1
            }
        }
    }
    // Day separator between messages.
    let DayMark = View{
        width: Fill
        height: Fit
        flow: Right
        align: Align{x: 0.5}
        margin: 0
        padding: 0
        chip := RoundedView{
            width: Fit
            height: Fit
            padding: Inset{left: 12. right: 12. top: 5. bottom: 5.}
            draw_bg.border_size: 0.0
            draw_bg.border_radius: 10.0
            draw_bg.color: look.day
            name := Label{
                width: Fit
                text: ""
                draw_text.color: look.soft
                draw_text.text_style.font_size: 12
                max_lines: 1
            }
        }
    }
    // Bounded by its row (Base.Line), like TextBubble's body.
    let Bubble = Quiet{
        width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}
        height: Fit
        // Tapping a media row must not pull key focus (and the IME) off the composer.
        grab_key_focus: false
        padding: Inset{left: 16. right: 16. top: 12. bottom: 12.}
        margin: Inset{left: 0. right: 0. top: 2. bottom: 2.}
        align: Align{x: 0 y: 0.5}
        label_walk: Walk{width: Fit, height: Fit}
        draw_text.max_lines: 40
        draw_text.text_overflow: Ellipsis
        draw_bg.border_radius: 12.0
        draw_text.text_style.font_size: 14
    }
    // Vertical body scroller — sibling of fixed chrome (bars/composer), never wraps them.
    let VScroll = ScrollYView{
        width: Fill
        height: Fill
        flow: Down
        scroll_bars: ScrollBars{
            show_scroll_x: false
            show_scroll_y: true
            scroll_bar_y.drag_scrolling: true
        }
    }
    // Horizontal toolbar scroller. Strip must be clearly taller than the chips
    // so Android has empty band above/below to pan. See MAKEPAD_UI.md § Scrolling.
    let HScroll = ScrollXView{
        width: Fill
        height: 96
        flow: Right
        spacing: 10
        padding: Inset{left: 10. right: 10. top: 20. bottom: 20.}
        align: Align{y: 0.5}
        scroll_bars: ScrollBars{
            show_scroll_x: true
            show_scroll_y: false
            scroll_bar_x.drag_scrolling: true
            scroll_bar_x.use_vertical_finger_scroll: true
        }
    }
    // Title row of every hub column (rail brand, chat list, open room). One
    // face with a fixed height, so the action strips under the titles start at
    // the same y in columns that sit side by side.
    let HeadRow = View{
        width: Fill
        height: 52
        flow: Right
        spacing: 10
        padding: Inset{left: 16. right: 16. top: 0. bottom: 0.}
        align: Align{y: 0.5}
    }
    // Hub action strip — tall finger band; title above stays compact (no HScroll).
    let ActionBar = ScrollXView{
        show_bg: true
        draw_bg.color: look.page
        width: Fill
        height: 96
        flow: Right
        spacing: 10
        padding: Inset{left: 16. right: 16. top: 20. bottom: 20.}
        align: Align{y: 0.5}
        scroll_bars: ScrollBars{
            show_scroll_x: true
            show_scroll_y: false
            scroll_bar_x.drag_scrolling: true
            scroll_bar_x.use_vertical_finger_scroll: true
        }
    }
    // Compact toolbar chip. 44 tall like IconBtn, so labelled chips and round
    // icons on one line share top, centre and bottom. The strip (96) stays
    // taller, which leaves the band above and below for horizontal pan.
    // Named BarChip (not Chip) so it never clashes with RosterRow.side.chip
    // (the Unknown badge) in Splash property paths.
    let BarChip = Quiet{
        height: 44
        padding: Inset{left: 12. right: 12. top: 0. bottom: 0.}
        draw_bg.border_radius: 22.0
        draw_text.text_style.font_size: 12
        grab_key_focus: false
    }

    // Export for `splash_ui.rs` (`use mod.widgets.*`).
    mod.widgets.WorldFonts = WorldFonts
    mod.widgets.WorldFontsBold = WorldFontsBold
    mod.widgets.Quiet = Quiet
    mod.widgets.Go = Go
    mod.widgets.Stop = Stop
    mod.widgets.StackPrimaryBtn = StackPrimaryBtn
    mod.widgets.StackSecondaryBtn = StackSecondaryBtn
    mod.widgets.StackStopBtn = StackStopBtn
    mod.widgets.ActionStack = ActionStack
    mod.widgets.HubDestBtn = HubDestBtn
    mod.widgets.PersonBtn = PersonBtn
    mod.widgets.LinkBtn = LinkBtn
    mod.widgets.Switch = Switch
    mod.widgets.WarningText = WarningText
    mod.widgets.CopyCard = CopyCard
    mod.widgets.CopyFact = CopyFact
    mod.widgets.Field = Field
    mod.widgets.IconBtn = IconBtn
    mod.widgets.ClearBtn = ClearBtn
    mod.widgets.IconGo = IconGo
    mod.widgets.CallTool = CallTool
    mod.widgets.Selectable = Selectable
    mod.widgets.TextBubble = TextBubble
    mod.widgets.DayMark = DayMark
    mod.widgets.ReactionRow = ReactionRow
    mod.widgets.PhotoBubble = PhotoBubble
    mod.widgets.VoiceBubble = VoiceBubble
    mod.widgets.Panel = Panel
    mod.widgets.Bar = Bar
    mod.widgets.RailTab = RailTab
    mod.widgets.RailTabOn = RailTabOn
    mod.widgets.NavChip = NavChip
    mod.widgets.NavChipOn = NavChipOn
    mod.widgets.NavMark = NavMark
    mod.widgets.NavMarkSlot = NavMarkSlot
    mod.widgets.RosterRow = RosterRow
    mod.widgets.FoundRow = FoundRow
    mod.widgets.MenuRow = MenuRow
    mod.widgets.MenuRowStop = MenuRowStop
    mod.widgets.Bubble = Bubble
    mod.widgets.VScroll = VScroll
    mod.widgets.HScroll = HScroll
    mod.widgets.HeadRow = HeadRow
    mod.widgets.ActionBar = ActionBar
    mod.widgets.BarChip = BarChip
}
