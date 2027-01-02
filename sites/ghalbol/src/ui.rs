// ghalbol.com — Makepad brand SPA (Wadhu pattern).
// Trademark: Gotigin. Company: GOTIGIN SOFTWARE & HARDWARE PRIVATE LIMITED.
// Brand: GhalBol. Legal/connect/download are HTML in the same Hosting tree.
script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    // The page's colours; shell/home.css and shell/boot.css have the same.
    let Night = #x0d0e22
    let NightCard = #x17162f
    let NightPic = #x211f41
    let NightBtn = #x2b2a4a
    let NightHover = #x3a3860
    let Dim = #xb9b5d2
    let Snow = #xffffff
    let Ember = #xffb983
    let Surface = #xf1f0f7
    let CallBand = #xdfe6fb
    let Foot = #xe4e2ef
    let PanelBg = #xffffff
    let Ink = #x14132b
    let Muted = #x55536f
    let Hover = #xe4e2ef
    let Border = #xcfcce0
    let Primary = #x1668f0
    let PrimaryHover = #x0f55cc
    let Sent = #x1668f0
    let Received = #x138a58
    let Select = #x0183fb44

    // Do not force sdf_luma_bias = 0.0 on Makepad 1f60033 — that collapses SDF
    // glyphs into solid bars on wasm. Leave the theme default.
    mod.widgets.Markdown.selectable = true
    mod.widgets.Markdown.draw_selection.color = Select
    mod.widgets.TextFlow.draw_selection.color = Select

    // Same pattern as apps/ghalbol splash_faces: point theme + widget classes at
    // allowlisted site fonts before any face prototypes capture text_style.
    let SiteFonts = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-Text.ttf") asc: -0.1 desc: 0.0}
    }
    let SiteFontsBold = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-SemiBold.ttf") asc: -0.1 desc: 0.0}
    }
    mod.theme.font_regular.font_family = SiteFonts
    mod.theme.font_label.font_family = SiteFonts
    mod.theme.font_bold.font_family = SiteFontsBold
    mod.theme.font_italic.font_family = SiteFonts
    mod.theme.font_bold_italic.font_family = SiteFontsBold
    mod.widgets.Label.draw_text.text_style.font_family = SiteFonts
    mod.widgets.Button.draw_text.text_style.font_family = SiteFonts
    mod.widgets.Markdown.draw_text.text_style.font_family = SiteFonts

    // Type: a Makepad unit is 4/3 CSS px. The dark bands have their own set.
    let Headline = Markdown{
        selectable: true
        height: Fit
        width: Fill
        padding: 0.
        paragraph_spacing: 0.
        pre_code_spacing: 0.
        font_color: Snow
        font_size: 42.
        text_style_normal: theme.font_bold{font_size: 42. line_spacing: 1.08}
        text_style_bold: theme.font_bold{font_size: 42. line_spacing: 1.08}
        draw_text +: { color: Snow text_style: theme.font_bold{font_size: 42. line_spacing: 1.08} }
        draw_selection +: { color: Select }
        draw_block +: { selection_color: Select }
    }
    let Subhead = Markdown{
        selectable: true
        height: Fit
        width: Fill
        padding: 0.
        paragraph_spacing: 0.
        pre_code_spacing: 0.
        font_color: Ink
        font_size: 30.
        text_style_normal: theme.font_bold{font_size: 30. line_spacing: 1.15}
        text_style_bold: theme.font_bold{font_size: 30. line_spacing: 1.15}
        draw_text +: { color: Ink text_style: theme.font_bold{font_size: 30. line_spacing: 1.15} }
        draw_selection +: { color: Select }
        draw_block +: { selection_color: Select }
    }
    let SubheadDark = Markdown{
        selectable: true
        height: Fit
        width: Fill
        padding: 0.
        paragraph_spacing: 0.
        pre_code_spacing: 0.
        font_color: Snow
        font_size: 30.
        text_style_normal: theme.font_bold{font_size: 30. line_spacing: 1.15}
        text_style_bold: theme.font_bold{font_size: 30. line_spacing: 1.15}
        draw_text +: { color: Snow text_style: theme.font_bold{font_size: 30. line_spacing: 1.15} }
        draw_selection +: { color: Select }
        draw_block +: { selection_color: Select }
    }
    let Lede = Markdown{
        selectable: true
        height: Fit
        width: Fill
        padding: 0.
        paragraph_spacing: 0.
        pre_code_spacing: 0.
        font_color: Ink
        font_size: 15.5
        text_style_normal: theme.font_regular{font_size: 15.5 line_spacing: 1.45}
        text_style_bold: theme.font_bold{font_size: 15.5 line_spacing: 1.45}
        draw_text +: { color: Ink text_style: theme.font_regular{font_size: 15.5 line_spacing: 1.45} }
        draw_selection +: { color: Select }
        draw_block +: { selection_color: Select }
    }
    let LedeDark = Markdown{
        selectable: true
        height: Fit
        width: Fill
        padding: 0.
        paragraph_spacing: 0.
        pre_code_spacing: 0.
        font_color: Dim
        font_size: 15.5
        text_style_normal: theme.font_regular{font_size: 15.5 line_spacing: 1.45}
        text_style_bold: theme.font_bold{font_size: 15.5 line_spacing: 1.45}
        draw_text +: { color: Dim text_style: theme.font_regular{font_size: 15.5 line_spacing: 1.45} }
        draw_selection +: { color: Select }
        draw_block +: { selection_color: Select }
    }
    let HeroLede = Markdown{
        selectable: true
        height: Fit
        width: Fill
        padding: 0.
        paragraph_spacing: 0.
        pre_code_spacing: 0.
        font_color: Snow
        font_size: 16.5
        text_style_normal: theme.font_regular{font_size: 16.5 line_spacing: 1.45}
        text_style_bold: theme.font_bold{font_size: 16.5 line_spacing: 1.45}
        draw_text +: { color: Snow text_style: theme.font_regular{font_size: 16.5 line_spacing: 1.45} }
        draw_selection +: { color: Select }
        draw_block +: { selection_color: Select }
    }
    let Body = Markdown{
        selectable: true
        height: Fit
        width: Fill
        padding: 0.
        paragraph_spacing: 0.
        pre_code_spacing: 0.
        font_color: Muted
        font_size: 13.5
        text_style_normal: theme.font_regular{font_size: 13.5 line_spacing: 1.45}
        text_style_bold: theme.font_bold{font_size: 13.5 line_spacing: 1.45}
        draw_text +: { color: Muted text_style: theme.font_regular{font_size: 13.5 line_spacing: 1.45} }
        draw_selection +: { color: Select }
        draw_block +: { selection_color: Select }
    }
    let BodyInk = Markdown{
        selectable: true
        height: Fit
        width: Fill
        padding: 0.
        paragraph_spacing: 0.
        pre_code_spacing: 0.
        font_color: Ink
        font_size: 13.5
        text_style_normal: theme.font_regular{font_size: 13.5 line_spacing: 1.45}
        text_style_bold: theme.font_bold{font_size: 13.5 line_spacing: 1.45}
        draw_text +: { color: Ink text_style: theme.font_regular{font_size: 13.5 line_spacing: 1.45} }
        draw_selection +: { color: Select }
        draw_block +: { selection_color: Select }
    }
    let BodyDark = Markdown{
        selectable: true
        height: Fit
        width: Fill
        padding: 0.
        paragraph_spacing: 0.
        pre_code_spacing: 0.
        font_color: Dim
        font_size: 13.5
        text_style_normal: theme.font_regular{font_size: 13.5 line_spacing: 1.45}
        text_style_bold: theme.font_bold{font_size: 13.5 line_spacing: 1.45}
        draw_text +: { color: Dim text_style: theme.font_regular{font_size: 13.5 line_spacing: 1.45} }
        draw_selection +: { color: Select }
        draw_block +: { selection_color: Select }
    }
    let BodySnow = Markdown{
        selectable: true
        height: Fit
        width: Fill
        padding: 0.
        paragraph_spacing: 0.
        pre_code_spacing: 0.
        font_color: Snow
        font_size: 14.5
        text_style_normal: theme.font_regular{font_size: 14.5 line_spacing: 1.4}
        text_style_bold: theme.font_bold{font_size: 14.5 line_spacing: 1.4}
        draw_text +: { color: Snow text_style: theme.font_regular{font_size: 14.5 line_spacing: 1.4} }
        draw_selection +: { color: Select }
        draw_block +: { selection_color: Select }
    }
    let CardTitle = Markdown{
        selectable: true
        height: Fit
        width: Fill
        padding: 0.
        paragraph_spacing: 0.
        pre_code_spacing: 0.
        font_color: Ink
        font_size: 17.
        text_style_normal: theme.font_bold{font_size: 17. line_spacing: 1.25}
        text_style_bold: theme.font_bold{font_size: 17. line_spacing: 1.25}
        draw_text +: { color: Ink text_style: theme.font_bold{font_size: 17. line_spacing: 1.25} }
        draw_selection +: { color: Select }
        draw_block +: { selection_color: Select }
    }
    let CardTitleDark = Markdown{
        selectable: true
        height: Fit
        width: Fill
        padding: 0.
        paragraph_spacing: 0.
        pre_code_spacing: 0.
        font_color: Snow
        font_size: 17.
        text_style_normal: theme.font_bold{font_size: 17. line_spacing: 1.25}
        text_style_bold: theme.font_bold{font_size: 17. line_spacing: 1.25}
        draw_text +: { color: Snow text_style: theme.font_bold{font_size: 17. line_spacing: 1.25} }
        draw_selection +: { color: Select }
        draw_block +: { selection_color: Select }
    }
    let RowTitleDark = Markdown{
        selectable: true
        height: Fit
        width: Fill
        padding: 0.
        paragraph_spacing: 0.
        pre_code_spacing: 0.
        font_color: Snow
        font_size: 13.5
        text_style_normal: theme.font_bold{font_size: 13.5 line_spacing: 1.45}
        text_style_bold: theme.font_bold{font_size: 13.5 line_spacing: 1.45}
        draw_text +: { color: Snow text_style: theme.font_bold{font_size: 13.5 line_spacing: 1.45} }
        draw_selection +: { color: Select }
        draw_block +: { selection_color: Select }
    }
    let LastDark = Markdown{
        selectable: true
        height: Fit
        width: Fill
        padding: 0.
        paragraph_spacing: 0.
        pre_code_spacing: 0.
        font_color: Ember
        font_size: 15.5
        text_style_normal: theme.font_bold{font_size: 15.5 line_spacing: 1.4}
        text_style_bold: theme.font_bold{font_size: 15.5 line_spacing: 1.4}
        draw_text +: { color: Ember text_style: theme.font_bold{font_size: 15.5 line_spacing: 1.4} }
        draw_selection +: { color: Select }
        draw_block +: { selection_color: Select }
    }
    let Tech = Markdown{
        selectable: true
        height: Fit
        width: Fill
        padding: 0.
        paragraph_spacing: 0.
        pre_code_spacing: 0.
        font_color: Muted
        font_size: 10.5
        text_style_normal: theme.font_bold{font_size: 10.5 line_spacing: 1.4}
        text_style_bold: theme.font_bold{font_size: 10.5 line_spacing: 1.4}
        draw_text +: { color: Muted text_style: theme.font_bold{font_size: 10.5 line_spacing: 1.4} }
        draw_selection +: { color: Select }
        draw_block +: { selection_color: Select }
    }
    let TechDark = Markdown{
        selectable: true
        height: Fit
        width: Fill
        padding: 0.
        paragraph_spacing: 0.
        pre_code_spacing: 0.
        font_color: Ember
        font_size: 10.5
        text_style_normal: theme.font_bold{font_size: 10.5 line_spacing: 1.4}
        text_style_bold: theme.font_bold{font_size: 10.5 line_spacing: 1.4}
        draw_text +: { color: Ember text_style: theme.font_bold{font_size: 10.5 line_spacing: 1.4} }
        draw_selection +: { color: Select }
        draw_block +: { selection_color: Select }
    }
    let PrimaryBtn = Button{
        width: Fit height: Fit
        padding: Inset{left: 22. right: 22. top: 16. bottom: 16.}
        grab_key_focus: false
        reset_hover_on_click: true
        text: ""
        draw_bg +: {
            color: Primary
            color_hover: PrimaryHover
            color_down: PrimaryHover
            color_focus: Primary
            border_size: 0.
            border_radius: 10.
        }
        draw_text +: {
            color: Snow
            color_hover: Snow
            color_down: Snow
            color_focus: Snow
            text_style: theme.font_bold{font_size: 13.}
        }
    }
    let GhostBtn = Button{
        width: Fit height: Fit
        padding: Inset{left: 20. right: 20. top: 16. bottom: 16.}
        grab_key_focus: false
        reset_hover_on_click: true
        text: ""
        draw_bg +: {
            color: PanelBg
            color_hover: Hover
            color_down: Hover
            color_focus: PanelBg
            border_radius: 10.
            border_color: Border
            border_size: 1.
        }
        draw_text +: {
            color: Ink
            color_hover: Ink
            color_down: Ink
            color_focus: Ink
            text_style: theme.font_bold{font_size: 13.}
        }
    }
    let NightGhostBtn = Button{
        width: Fit height: Fit
        padding: Inset{left: 20. right: 20. top: 16. bottom: 16.}
        grab_key_focus: false
        reset_hover_on_click: true
        text: ""
        draw_bg +: {
            color: NightBtn
            color_hover: NightHover
            color_down: NightHover
            color_focus: NightBtn
            border_size: 0.
            border_radius: 10.
        }
        draw_text +: {
            color: Snow
            color_hover: Snow
            color_down: Snow
            color_focus: Snow
            text_style: theme.font_bold{font_size: 13.}
        }
    }
    let FootBtn = Button{
        width: Fit height: Fit
        padding: Inset{left: 10. right: 10. top: 16. bottom: 16.}
        grab_key_focus: false
        reset_hover_on_click: true
        text: ""
        draw_bg +: {
            color: Foot
            color_hover: Border
            color_down: Border
            color_focus: Foot
            border_size: 0.
            border_radius: 10.
        }
        draw_text +: {
            color: Ink
            color_hover: Ink
            color_down: Ink
            color_focus: Ink
            text_style: theme.font_bold{font_size: 12.}
        }
    }
    // Opaque face (not transparent): transparent NavBtn faces interacted badly
    // with wasm SDF text on 1f60033 (round-3 F1). Wadhu uses opaque Indigo.
    let NavBtn = Button{
        width: Fit height: Fit
        padding: Inset{left: 12. right: 12. top: 16. bottom: 16.}
        grab_key_focus: false
        reset_hover_on_click: true
        text: ""
        draw_bg +: {
            color: Night
            color_hover: NightBtn
            color_down: NightBtn
            color_focus: Night
            border_size: 0.
            border_radius: 10.
        }
        draw_text +: {
            color: Snow
            color_hover: Snow
            color_down: Snow
            color_focus: Snow
            text_style: theme.font_bold{font_size: 12.5}
        }
    }
    let Band = SolidView{
        width: Fill height: Fit
        padding: Inset{left: 64. right: 64. top: 88. bottom: 88.}
        draw_bg +: { color: Surface }
        flow: Down
        spacing: 14.
    }
    let NightBand = SolidView{
        width: Fill height: Fit
        padding: Inset{left: 64. right: 64. top: 88. bottom: 88.}
        draw_bg +: { color: Night }
        flow: Down
        spacing: 14.
    }
    let CallsBand = SolidView{
        width: Fill height: Fit
        padding: Inset{left: 64. right: 64. top: 88. bottom: 88.}
        draw_bg +: { color: CallBand }
        flow: Down
        spacing: 14.
    }
    let Panel = RoundedView{
        width: Fill height: Fit
        padding: Inset{left: 24. right: 24. top: 24. bottom: 24.}
        draw_bg +: { color: PanelBg border_radius: 9. }
        flow: Down
    }
    let NightPanel = RoundedView{
        width: Fill height: Fit
        padding: Inset{left: 24. right: 24. top: 24. bottom: 24.}
        draw_bg +: { color: NightCard border_radius: 9. }
        flow: Down
    }
    let Inner = View{
        width: Fill height: Fit
        flow: Down
        spacing: 14.
    }
    let Cards = View{
        width: Fill height: Fit
        flow: Right
        spacing: 16.
        margin: Inset{top: 22.}
    }
    let Buttons = View{
        width: Fill height: Fit
        flow: Right { wrap: true }
        spacing: 12.
        wrap_spacing: 10.
        margin: Inset{top: 10.}
    }
    let Rule = SolidView{
        width: Fill height: 1.
        draw_bg +: { color: Border }
    }
    let NightRule = SolidView{
        width: Fill height: 1.
        draw_bg +: { color: NightHover }
    }
    // A picture that fills its place and has round corners.
    let Photo = Image{
        width: Fill height: Fill
        fit: ImageFit.CropToFill
        draw_bg +: {
            pixel: fn() {
                let c = self.get_color()
                let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                sdf.box(0.5 0.5 self.rect_size.x - 1.0 self.rect_size.y - 1.0 8.0)
                sdf.fill_premul(Pal.premul(vec4(c.xyz, c.w * self.opacity)))
                return sdf.result
            }
        }
    }
    let Pic = RoundedView{
        width: Fill height: 250.
        flow: Overlay
        align: Align{x: 0.5 y: 0.5}
        draw_bg +: { color: NightPic border_radius: 8. }
    }
    let Bubble = RoundedView{
        width: Fit height: Fit
        padding: Inset{left: 20. right: 20. top: 15. bottom: 15.}
        draw_bg +: { color: Sent border_radius: 9. }
    }
    let BubbleText = Label{
        width: Fit
        text: ""
        draw_text +: {
            color: Snow
            text_style: theme.font_regular{font_size: 15.5}
        }
    }

    // Per-script faces for the language packs: Plex for Latin runs (brand,
    // numbers) plus the script's Noto / CJK face. A FontFamily fetches its
    // members only when something draws with it, so an English visit loads
    // Plex alone. main.rs (apply_script_fonts) moves the translated widgets
    // onto these; Cyrillic and Greek stay on Plex, which covers them.
    let UiCyrillic = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-Text.ttf") asc: -0.1 desc: 0.0}
    }
    let UiGreek = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-Text.ttf") asc: -0.1 desc: 0.0}
    }
    let UiDevanagari = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-Text.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansDevanagari-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiBengali = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-Text.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansBengali-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiGurmukhi = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-Text.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansGurmukhi-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiGujarati = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-Text.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansGujarati-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiOriya = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-Text.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansOriya-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiTamil = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-Text.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansTamil-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiTelugu = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-Text.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansTelugu-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiKannada = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-Text.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansKannada-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiMalayalam = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-Text.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansMalayalam-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiSinhala = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-Text.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansSinhala-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiArabic = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-Text.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansArabic-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiHebrew = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-Text.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansHebrew-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiThaana = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-Text.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansThaana-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiTibetan = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-Text.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSerifTibetan-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiOlChiki = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-Text.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansOlChiki-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiMeetei = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-Text.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansMeeteiMayek-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiThai = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-Text.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansThai-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiLao = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-Text.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansLao-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiKhmer = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-Text.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansKhmer-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiMyanmar = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-Text.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansMyanmar-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiEthiopic = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-Text.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansEthiopic-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiArmenian = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-Text.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansArmenian-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiGeorgian = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-Text.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansGeorgian-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiCjkSc = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-Text.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/SiteCJK-SC.otf") asc: 0.0 desc: 0.0}
    }
    let UiCjkTc = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-Text.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/SiteCJK-TC.otf") asc: 0.0 desc: 0.0}
    }
    let UiCjkJp = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-Text.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/SiteCJK-JP.otf") asc: 0.0 desc: 0.0}
    }
    let UiCjkKr = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-Text.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/SiteCJK-KR.otf") asc: 0.0 desc: 0.0}
    }
    let UiLatinExt = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-Text.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSans-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiDevanagariBold = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-SemiBold.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansDevanagari-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiBengaliBold = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-SemiBold.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansBengali-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiGurmukhiBold = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-SemiBold.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansGurmukhi-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiGujaratiBold = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-SemiBold.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansGujarati-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiOriyaBold = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-SemiBold.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansOriya-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiTamilBold = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-SemiBold.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansTamil-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiTeluguBold = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-SemiBold.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansTelugu-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiKannadaBold = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-SemiBold.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansKannada-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiMalayalamBold = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-SemiBold.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansMalayalam-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiSinhalaBold = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-SemiBold.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansSinhala-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiArabicBold = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-SemiBold.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansArabic-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiHebrewBold = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-SemiBold.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansHebrew-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiThaanaBold = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-SemiBold.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansThaana-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiTibetanBold = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-SemiBold.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSerifTibetan-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiOlChikiBold = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-SemiBold.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansOlChiki-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiMeeteiBold = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-SemiBold.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansMeeteiMayek-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiThaiBold = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-SemiBold.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansThai-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiLaoBold = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-SemiBold.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansLao-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiKhmerBold = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-SemiBold.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansKhmer-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiMyanmarBold = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-SemiBold.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansMyanmar-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiEthiopicBold = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-SemiBold.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansEthiopic-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiArmenianBold = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-SemiBold.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansArmenian-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiGeorgianBold = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-SemiBold.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSansGeorgian-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    let UiCjkScBold = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-SemiBold.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/SiteCJK-SC.otf") asc: 0.0 desc: 0.0}
    }
    let UiCjkTcBold = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-SemiBold.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/SiteCJK-TC.otf") asc: 0.0 desc: 0.0}
    }
    let UiCjkJpBold = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-SemiBold.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/SiteCJK-JP.otf") asc: 0.0 desc: 0.0}
    }
    let UiCjkKrBold = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-SemiBold.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/SiteCJK-KR.otf") asc: 0.0 desc: 0.0}
    }
    let UiLatinExtBold = FontFamily{
        latin := FontMember{res: crate_resource("self:resources/fonts/IBMPlexSans-SemiBold.ttf") asc: -0.1 desc: 0.0}
        script := FontMember{res: crate_resource("self:resources/fonts/NotoSans-Regular.ttf") asc: 0.0 desc: 0.0}
    }
    // Buttons keep their draw_text private on this Makepad, so main.rs
    // (set_button_font) switches them by name through script_apply_eval.
    // Every button on the page is bold: only the bold faces are listed.
    mod.site_fonts = {
        latin_bold: SiteFontsBold
        devanagari_bold: UiDevanagariBold
        bengali_bold: UiBengaliBold
        gurmukhi_bold: UiGurmukhiBold
        gujarati_bold: UiGujaratiBold
        oriya_bold: UiOriyaBold
        tamil_bold: UiTamilBold
        telugu_bold: UiTeluguBold
        kannada_bold: UiKannadaBold
        malayalam_bold: UiMalayalamBold
        sinhala_bold: UiSinhalaBold
        arabic_bold: UiArabicBold
        hebrew_bold: UiHebrewBold
        thaana_bold: UiThaanaBold
        tibetan_bold: UiTibetanBold
        olchiki_bold: UiOlChikiBold
        meetei_bold: UiMeeteiBold
        thai_bold: UiThaiBold
        lao_bold: UiLaoBold
        khmer_bold: UiKhmerBold
        myanmar_bold: UiMyanmarBold
        ethiopic_bold: UiEthiopicBold
        armenian_bold: UiArmenianBold
        georgian_bold: UiGeorgianBold
        cjk_sc_bold: UiCjkScBold
        cjk_tc_bold: UiCjkTcBold
        cjk_jp_bold: UiCjkJpBold
        cjk_kr_bold: UiCjkKrBold
        latin_ext_bold: UiLatinExtBold
    }

    startup() do #(App::script_component(vm)){
        ui: Root{
            main_window := Window{
                window.title: "GhalBol — encrypted messenger"
                window.inner_size: vec2(1280, 800)
                pass.clear_color: Night
                body +: {
                    width: Fill
                    height: Fill
                    flow: Down
                    shell := SolidView{
                        width: Fill height: Fill
                        draw_bg +: { color: Surface }
                        flow: Down
                        top := SolidView{
                            width: Fill height: Fit
                            padding: Inset{left: 24. right: 24. top: 12. bottom: 12.}
                            draw_bg +: { color: Night }
                            flow: Down
                            spacing: 8.
                            align: Align{y: 0.5}
                            top_chrome := View{
                                width: Fill height: Fit
                                flow: Right
                                spacing: 10.
                                align: Align{y: 0.5}
                                brand_home := View{
                                    width: Fit height: Fit
                                    flow: Right
                                    spacing: 10.
                                    align: Align{y: 0.5}
                                    cursor: MouseCursor.Hand
                                    brand_icon := Image{
                                        width: 40 height: 40
                                        fit: ImageFit.Stretch
                                        src: crate_resource("self:resources/media/icon.webp")
                                    }
                                    brand_name := Label{
                                        width: Fit
                                        text: "GhalBol"
                                        draw_text +: {
                                            color: Snow
                                            text_style: theme.font_bold{font_size: 15.}
                                        }
                                    }
                                }
                                top_spacer := View{ width: Fill height: 1. }
                                nav_toggle := NavBtn{ text: "Menu" }
                            }
                            topnav := View{
                                visible: false
                                width: Fill height: Fit
                                flow: Down
                                spacing: 8.
                                wrap_spacing: 8.
                                align: Align{y: 0.5}
                                nav_how := NavBtn{ text: "How it works" }
                                nav_see := NavBtn{ text: "What we see" }
                                nav_encryption := NavBtn{ text: "Encryption" }
                                nav_get := NavBtn{ text: "Get GhalBol" }
                                nav_lang := NavBtn{ text: "EN" }
                            }
                        }
                        page := ScrollYView{
                            width: Fill
                            height: Fill
                            flow: Down

                            hero := SolidView{
                                width: Fill height: 680.
                                flow: Overlay
                                draw_bg +: { color: Night }
                                hero_wide := Image{
                                    width: Fill height: Fill
                                    fit: ImageFit.CropToFill
                                    src: crate_resource("self:resources/media/hero-wide.webp")
                                }
                                hero_tall := Image{
                                    visible: false
                                    width: Fill height: 420.
                                    fit: ImageFit.CropToFill
                                    src: crate_resource("self:resources/media/hero-tall.webp")
                                }
                                hero_copy := View{
                                    width: 420. height: Fit
                                    flow: Down
                                    spacing: 18.
                                    hero_title := Headline{ body: "No border between people." }
                                    hero_lede := HeroLede{ body: "Messages and calls that only you and the people you talk to can open. No phone number, no email address." }
                                    Buttons{
                                        cta_get := PrimaryBtn{ text: "Get GhalBol" }
                                        cta_how := NightGhostBtn{ text: "How it protects you" }
                                    }
                                }
                            }

                            story := NightBand{
                                story_title := SubheadDark{ body: "Follow one message." }
                                story_lede := LedeDark{ body: "You write “I have arrived.” This is what happens next." }
                                story_cards := Cards{
                                    step1 := NightPanel{
                                        padding: 12.
                                        step1_in := Inner{
                                            Pic{ Bubble{ story_sent := BubbleText{ text: "I have arrived." } } }
                                            View{
                                                width: Fill height: Fit
                                                flow: Down
                                                spacing: 14.
                                                padding: Inset{left: 12. right: 12. top: 12. bottom: 14.}
                                                step1_title := CardTitleDark{ body: "Your device locks it." }
                                                step1_body := BodyDark{ body: "It goes into a box that only the other person’s device can open. Your device signs it, so they know it is from you." }
                                                TechDark{ body: "ECDH · AES-256-GCM" }
                                            }
                                        }
                                    }
                                    step2 := NightPanel{
                                        padding: 12.
                                        step2_in := Inner{
                                            Pic{
                                                Photo{ src: crate_resource("self:resources/media/server.webp") }
                                                View{
                                                    width: Fill height: Fill
                                                    flow: Down
                                                    align: Align{x: 0.5 y: 1.0}
                                                    padding: 14.
                                                    RoundedView{
                                                        width: Fill height: Fit
                                                        padding: 12.
                                                        draw_bg +: { color: #x0d0e22dd border_radius: 6. }
                                                        Label{
                                                            width: Fill
                                                            text: "riNzzcnPkDkj p4Wa8uvY4ZbQ d9tiFYw8sjrm vx6fW3E4pyTU 4sKEIc/VmMqc VIX9/zfK7XOW pxKRrpfPuKBC"
                                                            draw_text +: {
                                                                color: #xffd9b8
                                                                text_style: theme.font_regular{font_size: 10.5 line_spacing: 1.4}
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                            View{
                                                width: Fill height: Fit
                                                flow: Down
                                                spacing: 14.
                                                padding: Inset{left: 12. right: 12. top: 12. bottom: 14.}
                                                step2_title := CardTitleDark{ body: "We carry it, and we can’t open it." }
                                                step2_body := BodyDark{ body: "This is how your words look on our server. We have no key that turns them back." }
                                                TechDark{ body: "End-to-end" }
                                            }
                                        }
                                    }
                                    step3 := NightPanel{
                                        padding: 12.
                                        step3_in := Inner{
                                            Pic{ Bubble{ draw_bg +: { color: Received } story_got := BubbleText{ text: "I have arrived." } } }
                                            View{
                                                width: Fill height: Fit
                                                flow: Down
                                                spacing: 14.
                                                padding: Inset{left: 12. right: 12. top: 12. bottom: 14.}
                                                step3_title := CardTitleDark{ body: "Only their device opens it." }
                                                step3_body := BodyDark{ body: "It tells us that the message has arrived. We erase the box at once." }
                                                TechDark{ body: "SQLite secure_delete" }
                                            }
                                        }
                                    }
                                }
                                story_last_box := View{
                                    width: Fill height: Fit
                                    margin: Inset{top: 12.}
                                    story_last := LastDark{ body: "Nobody picks it up? Then we erase it after 30 days." }
                                }
                            }

                            see := Band{
                                see_title := Subhead{ body: "What our server sees." }
                                see_lede := Lede{ body: "We would rather tell you exactly what we see than promise that we see nothing." }
                                see_cards := Cards{
                                    cant := NightPanel{
                                        cant_in := Inner{
                                                spacing: 17.
                                            cant_title := CardTitleDark{ body: "We can’t see" }
                                            NightRule{}
                                            cant_write := BodySnow{ body: "What you write" }
                                            NightRule{}
                                            cant_photos := BodySnow{ body: "Your photos and voice notes" }
                                            NightRule{}
                                            cant_calls := BodySnow{ body: "What you say and show in a call" }
                                            NightRule{}
                                            cant_key := BodySnow{ body: "Your private key and your password" }
                                        }
                                    }
                                    do_see := Panel{
                                        do_in := Inner{
                                            do_title := CardTitle{ body: "We do see" }
                                            Rule{}
                                            do_record := BodyInk{ body: "Which key writes to which key, when, and how large the message is. We erase this note 30 days after the message was picked up or ran out." }
                                            Rule{}
                                            do_calls := BodyInk{ body: "When a call goes through our server, and how long it takes. This note holds no keys, names or addresses." }
                                            Rule{}
                                            do_address := BodyInk{ body: "Your internet address while you are connected, as every website does. We keep no list. Only when something fails can it stay in an error log." }
                                        }
                                    }
                                }
                                Buttons{
                                    cta_see_more := GhostBtn{ text: "See the whole list" }
                                }
                            }

                            calls := CallsBand{
                                calls_row := View{
                                    width: Fill height: Fit
                                    flow: Right
                                    spacing: 56.
                                    align: Align{y: 0.5}
                                    View{
                                        width: Fill height: Fit
                                        flow: Down
                                        spacing: 16.
                                        calls_title := Subhead{ body: "Calls go straight to the other person." }
                                        calls_body := Lede{ body: "Voice and video with your contacts run from device to device whenever the networks allow it. When they don’t, our server passes the call on. It stays locked, so we can’t listen or watch." }
                                        calls_hide := Lede{ body: "You don’t want the other person to see your internet address? Switch on “Hide my address”." }
                                        Tech{ body: "AES-256-GCM · QUIC" }
                                    }
                                    calls_visual := View{
                                        width: Fill height: Fit
                                        align: Align{x: 0.5}
                                        RoundedView{
                                            width: 290. height: 503.
                                            padding: 8.
                                            draw_bg +: { color: #x0b0b18 border_radius: 16. }
                                            Image{
                                                width: Fill height: Fill
                                                fit: ImageFit.CropToFill
                                                draw_bg +: {
                                                    pixel: fn() {
                                                        let c = self.get_color()
                                                        let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                                                        sdf.box(0.5 0.5 self.rect_size.x - 1.0 self.rect_size.y - 1.0 13.0)
                                                        sdf.fill_premul(Pal.premul(vec4(c.xyz, c.w * self.opacity)))
                                                        return sdf.result
                                                    }
                                                }
                                                src: crate_resource("self:resources/media/call.webp")
                                            }
                                        }
                                    }
                                }
                            }

                            own := Band{
                                own_title := Subhead{ body: "What is yours stays yours." }
                                own_lede := Lede{ body: "Take it with you whenever you like. The app explains each choice, and you decide." }
                                own_cards := Cards{
                                    own_contacts := Panel{
                                        own_contacts_in := Inner{
                                            own_contacts_title := CardTitle{ body: "Your contacts" }
                                            own_contacts_body := Body{ body: "Save them in a file: locked with a password, or open, so that you can read it yourself." }
                                            Tech{ body: "JSON" }
                                        }
                                    }
                                    own_account := Panel{
                                        own_account_in := Inner{
                                            own_account_title := CardTitle{ body: "Your account" }
                                            own_account_body := Body{ body: "It is a key, made on your own device. See it, save it, and open your account on a new device." }
                                            Tech{ body: "secp256k1 · Ed25519 · P-256" }
                                        }
                                    }
                                    own_chats := Panel{
                                        own_chats_in := Inner{
                                            own_chats_title := CardTitle{ body: "Your chats" }
                                            own_chats_body := Body{ body: "They are stored locked on your own device, not on our server. Keep a locked copy if you want one." }
                                            Tech{ body: "XChaCha20-Poly1305 · Argon2id" }
                                        }
                                    }
                                }
                            }

                            check := NightBand{
                                check_title := SubheadDark{ body: "For those who want to check." }
                                check_lede := LedeDark{ body: "Well-known building blocks, and open source code. Don’t take our word for it." }
                                View{
                                    width: Fill height: Fit
                                    flow: Down
                                    margin: Inset{top: 20. bottom: 8.}
                                    NightRule{}
                                    check_messages_row := View{
                                        width: Fill height: Fit
                                        flow: Right
                                        spacing: 24.
                                        padding: Inset{top: 14. bottom: 14.}
                                        check_messages_name := View{
                                            width: 260. height: Fit
                                            check_messages := RowTitleDark{ body: "Messages" }
                                        }
                                        BodyDark{ body: "ECDH · AES-256-GCM · ECDSA / Ed25519" }
                                    }
                                    NightRule{}
                                    check_link_row := View{
                                        width: Fill height: Fit
                                        flow: Right
                                        spacing: 24.
                                        padding: Inset{top: 14. bottom: 14.}
                                        check_link_name := View{
                                            width: 260. height: Fit
                                            check_link := RowTitleDark{ body: "Connection between two devices" }
                                        }
                                        BodyDark{ body: "Noise XX · X25519 · ChaCha20-Poly1305 · BLAKE2s" }
                                    }
                                    NightRule{}
                                    check_calls_row := View{
                                        width: Fill height: Fit
                                        flow: Right
                                        spacing: 24.
                                        padding: Inset{top: 14. bottom: 14.}
                                        check_calls_name := View{
                                            width: 260. height: Fit
                                            check_calls := RowTitleDark{ body: "Calls" }
                                        }
                                        BodyDark{ body: "X25519 · HKDF · AES-256-GCM · QUIC" }
                                    }
                                    NightRule{}
                                    check_device_row := View{
                                        width: Fill height: Fit
                                        flow: Right
                                        spacing: 24.
                                        padding: Inset{top: 14. bottom: 14.}
                                        check_device_name := View{
                                            width: 260. height: Fit
                                            check_device := RowTitleDark{ body: "On your device" }
                                        }
                                        BodyDark{ body: "Argon2id · XChaCha20-Poly1305" }
                                    }
                                    NightRule{}
                                    check_promise_row := View{
                                        width: Fill height: Fit
                                        flow: Right
                                        spacing: 24.
                                        padding: Inset{top: 14. bottom: 14.}
                                        check_promise_name := View{
                                            width: 260. height: Fit
                                            check_promise := RowTitleDark{ body: "What we don’t promise" }
                                        }
                                        check_promise_body := BodyDark{ body: "No outside company has examined GhalBol’s security yet. We write the limits down too, openly." }
                                    }
                                    NightRule{}
                                }
                                Buttons{
                                    cta_read := PrimaryBtn{ text: "Read how it works" }
                                    cta_source := NightGhostBtn{ text: "Source code on GitHub" }
                                }
                            }

                            get := Band{
                                get_title := Subhead{ body: "Get GhalBol" }
                                get_lede := Lede{ body: "Install it, share your invitation as a link or QR picture, and talk." }
                                get_cards := Cards{
                                    get_android := Panel{
                                        spacing: 16.
                                        CardTitle{ body: "Android" }
                                        Buttons{
                                            margin: 0.
                                            cta_google_play := PrimaryBtn{ text: "Google Play" }
                                            cta_android_dl := GhostBtn{ text: "Download" }
                                        }
                                    }
                                    get_windows := Panel{
                                        spacing: 16.
                                        CardTitle{ body: "Windows" }
                                        cta_microsoft_store := PrimaryBtn{ text: "Microsoft Store" }
                                    }
                                    get_linux := Panel{
                                        spacing: 16.
                                        CardTitle{ body: "Linux" }
                                        cta_linux := GhostBtn{ text: "Download" }
                                    }
                                }
                                get_cards_apple := Cards{
                                    get_iphone := Panel{
                                        spacing: 16.
                                        CardTitle{ body: "iPhone" }
                                        cta_app_store := PrimaryBtn{ text: "App Store" }
                                    }
                                    get_mac := Panel{
                                        spacing: 16.
                                        CardTitle{ body: "Mac" }
                                        cta_mac_dl := GhostBtn{ text: "Download" }
                                    }
                                }
                            }

                            reach := CallsBand{
                                reach_title := Subhead{ body: "Write to the person who makes GhalBol." }
                                reach_body := Lede{ body: "You don’t have to say who you are. No phone number, no email address. Your message is locked, like every other." }
                                Buttons{
                                    cta_reach := PrimaryBtn{ text: "Write to me on GhalBol" }
                                }
                            }

                            closing := SolidView{
                                width: Fill height: Fit
                                draw_bg +: { color: Foot }
                                flow: Down
                                spacing: 12.
                                foot_nav := View{
                                    width: Fill height: Fit
                                    flow: Right { wrap: true }
                                    spacing: 6.
                                    wrap_spacing: 4.
                                    margin: Inset{left: -10.}
                                    foot_encryption := FootBtn{ text: "Encryption" }
                                    foot_privacy := FootBtn{ text: "Privacy" }
                                    foot_terms := FootBtn{ text: "Terms" }
                                    foot_support := FootBtn{ text: "Support" }
                                    foot_deletion := FootBtn{ text: "Data deletion" }
                                    foot_cancellation := FootBtn{ text: "Cancellation" }
                                    foot_about := FootBtn{ text: "About" }
                                    foot_gotigin := FootBtn{ text: "gotigin.com" }
                                }
                                Body{ body: "GhalBol · GOTIGIN SOFTWARE & HARDWARE PRIVATE LIMITED · © 2027" }
                            }

                            i18n_fonts := View{
                                visible: false
                                width: 0 height: 0
                                font_cyrillic := Label{text: "" draw_text +: {text_style: theme.font_regular{font_family: UiCyrillic}}}
                                font_greek := Label{text: "" draw_text +: {text_style: theme.font_regular{font_family: UiGreek}}}
                                font_devanagari := Label{text: "" draw_text +: {text_style: theme.font_regular{font_family: UiDevanagari}}}
                                font_bengali := Label{text: "" draw_text +: {text_style: theme.font_regular{font_family: UiBengali}}}
                                font_gurmukhi := Label{text: "" draw_text +: {text_style: theme.font_regular{font_family: UiGurmukhi}}}
                                font_gujarati := Label{text: "" draw_text +: {text_style: theme.font_regular{font_family: UiGujarati}}}
                                font_oriya := Label{text: "" draw_text +: {text_style: theme.font_regular{font_family: UiOriya}}}
                                font_tamil := Label{text: "" draw_text +: {text_style: theme.font_regular{font_family: UiTamil}}}
                                font_telugu := Label{text: "" draw_text +: {text_style: theme.font_regular{font_family: UiTelugu}}}
                                font_kannada := Label{text: "" draw_text +: {text_style: theme.font_regular{font_family: UiKannada}}}
                                font_malayalam := Label{text: "" draw_text +: {text_style: theme.font_regular{font_family: UiMalayalam}}}
                                font_sinhala := Label{text: "" draw_text +: {text_style: theme.font_regular{font_family: UiSinhala}}}
                                font_arabic := Label{text: "" draw_text +: {text_style: theme.font_regular{font_family: UiArabic}}}
                                font_hebrew := Label{text: "" draw_text +: {text_style: theme.font_regular{font_family: UiHebrew}}}
                                font_thaana := Label{text: "" draw_text +: {text_style: theme.font_regular{font_family: UiThaana}}}
                                font_tibetan := Label{text: "" draw_text +: {text_style: theme.font_regular{font_family: UiTibetan}}}
                                font_olchiki := Label{text: "" draw_text +: {text_style: theme.font_regular{font_family: UiOlChiki}}}
                                font_meetei := Label{text: "" draw_text +: {text_style: theme.font_regular{font_family: UiMeetei}}}
                                font_thai := Label{text: "" draw_text +: {text_style: theme.font_regular{font_family: UiThai}}}
                                font_lao := Label{text: "" draw_text +: {text_style: theme.font_regular{font_family: UiLao}}}
                                font_khmer := Label{text: "" draw_text +: {text_style: theme.font_regular{font_family: UiKhmer}}}
                                font_myanmar := Label{text: "" draw_text +: {text_style: theme.font_regular{font_family: UiMyanmar}}}
                                font_ethiopic := Label{text: "" draw_text +: {text_style: theme.font_regular{font_family: UiEthiopic}}}
                                font_armenian := Label{text: "" draw_text +: {text_style: theme.font_regular{font_family: UiArmenian}}}
                                font_georgian := Label{text: "" draw_text +: {text_style: theme.font_regular{font_family: UiGeorgian}}}
                                font_cjk_sc := Label{text: "" draw_text +: {text_style: theme.font_regular{font_family: UiCjkSc}}}
                                font_cjk_tc := Label{text: "" draw_text +: {text_style: theme.font_regular{font_family: UiCjkTc}}}
                                font_cjk_jp := Label{text: "" draw_text +: {text_style: theme.font_regular{font_family: UiCjkJp}}}
                                font_cjk_kr := Label{text: "" draw_text +: {text_style: theme.font_regular{font_family: UiCjkKr}}}
                                font_latin_ext := Label{text: "" draw_text +: {text_style: theme.font_regular{font_family: UiLatinExt}}}
                                font_latin := Label{text: "" draw_text +: {text_style: theme.font_regular{font_family: SiteFonts}}}
                                font_latin_bold := Label{text: "" draw_text +: {text_style: theme.font_bold{font_family: SiteFontsBold}}}
                                font_devanagari_bold := Label{text: "" draw_text +: {text_style: theme.font_bold{font_family: UiDevanagariBold}}}
                                font_bengali_bold := Label{text: "" draw_text +: {text_style: theme.font_bold{font_family: UiBengaliBold}}}
                                font_gurmukhi_bold := Label{text: "" draw_text +: {text_style: theme.font_bold{font_family: UiGurmukhiBold}}}
                                font_gujarati_bold := Label{text: "" draw_text +: {text_style: theme.font_bold{font_family: UiGujaratiBold}}}
                                font_oriya_bold := Label{text: "" draw_text +: {text_style: theme.font_bold{font_family: UiOriyaBold}}}
                                font_tamil_bold := Label{text: "" draw_text +: {text_style: theme.font_bold{font_family: UiTamilBold}}}
                                font_telugu_bold := Label{text: "" draw_text +: {text_style: theme.font_bold{font_family: UiTeluguBold}}}
                                font_kannada_bold := Label{text: "" draw_text +: {text_style: theme.font_bold{font_family: UiKannadaBold}}}
                                font_malayalam_bold := Label{text: "" draw_text +: {text_style: theme.font_bold{font_family: UiMalayalamBold}}}
                                font_sinhala_bold := Label{text: "" draw_text +: {text_style: theme.font_bold{font_family: UiSinhalaBold}}}
                                font_arabic_bold := Label{text: "" draw_text +: {text_style: theme.font_bold{font_family: UiArabicBold}}}
                                font_hebrew_bold := Label{text: "" draw_text +: {text_style: theme.font_bold{font_family: UiHebrewBold}}}
                                font_thaana_bold := Label{text: "" draw_text +: {text_style: theme.font_bold{font_family: UiThaanaBold}}}
                                font_tibetan_bold := Label{text: "" draw_text +: {text_style: theme.font_bold{font_family: UiTibetanBold}}}
                                font_olchiki_bold := Label{text: "" draw_text +: {text_style: theme.font_bold{font_family: UiOlChikiBold}}}
                                font_meetei_bold := Label{text: "" draw_text +: {text_style: theme.font_bold{font_family: UiMeeteiBold}}}
                                font_thai_bold := Label{text: "" draw_text +: {text_style: theme.font_bold{font_family: UiThaiBold}}}
                                font_lao_bold := Label{text: "" draw_text +: {text_style: theme.font_bold{font_family: UiLaoBold}}}
                                font_khmer_bold := Label{text: "" draw_text +: {text_style: theme.font_bold{font_family: UiKhmerBold}}}
                                font_myanmar_bold := Label{text: "" draw_text +: {text_style: theme.font_bold{font_family: UiMyanmarBold}}}
                                font_ethiopic_bold := Label{text: "" draw_text +: {text_style: theme.font_bold{font_family: UiEthiopicBold}}}
                                font_armenian_bold := Label{text: "" draw_text +: {text_style: theme.font_bold{font_family: UiArmenianBold}}}
                                font_georgian_bold := Label{text: "" draw_text +: {text_style: theme.font_bold{font_family: UiGeorgianBold}}}
                                font_cjk_sc_bold := Label{text: "" draw_text +: {text_style: theme.font_bold{font_family: UiCjkScBold}}}
                                font_cjk_tc_bold := Label{text: "" draw_text +: {text_style: theme.font_bold{font_family: UiCjkTcBold}}}
                                font_cjk_jp_bold := Label{text: "" draw_text +: {text_style: theme.font_bold{font_family: UiCjkJpBold}}}
                                font_cjk_kr_bold := Label{text: "" draw_text +: {text_style: theme.font_bold{font_family: UiCjkKrBold}}}
                                font_latin_ext_bold := Label{text: "" draw_text +: {text_style: theme.font_bold{font_family: UiLatinExtBold}}}
                            }
                        }
                    }
                }
            }
        }
    }
}
