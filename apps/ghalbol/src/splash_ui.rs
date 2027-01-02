//! App window tree Splash module.

use makepad_widgets::*;
use crate::App;

script_mod! {
    use mod.prelude.widgets.*

    let look = mod.look
    use mod.widgets.*

    // `mod.state` is created in `App::script_mod` just before this script
    // runs. The window tree below reads it as `state.…`.
    let state = mod.state

    startup() do #(App::script_component(vm)){
        ui: Root{
            on_startup: ||{
                ui.identity_copy.render()
            }
            main_window := Window{
                window.inner_size: vec2(1180, 760)
                window.title: "GhalBol"
                // A press on an empty place may begin a scroll, which leaves the keyboard open.
                // A tap there closes it: a text field gives up the cursor by itself.
                grab_key_focus: false
                // Match Android launch chrome — avoid a long black GL clear before first paint.
                pass +: {clear_color: look.page}
                // Drawn only by Makepad without a window system. Its real program takes an old
                // tablet 11 seconds to compile, while the first screen waits.
                draw_cursor +: {pixel: fn() {return vec4(0.0, 0.0, 0.0, 0.0)}}
                // Makepad dark theme draws caption glyphs with color_label_inner (near-white)
                // on a transparent caption bar. Our clear is light, so min/max/close vanish
                // under Wayland custom chrome. Force our own bar and glyphs.
                caption_bar +: {
                    draw_bg.color: look.page
                    caption_label +: {
                        label +: {draw_text +: {color: look.ink}}
                    }
                    windows_buttons +: {
                        min +: {
                            draw_bg +: {
                                color: look.ink
                                color_hover: look.ink
                                color_down: look.ink
                                bg_color_hover: look.hover
                                bg_color_down: look.down
                            }
                        }
                        max +: {
                            draw_bg +: {
                                color: look.ink
                                color_hover: look.ink
                                color_down: look.ink
                                bg_color_hover: look.hover
                                bg_color_down: look.down
                            }
                        }
                        close +: {
                            draw_bg +: {
                                color: look.ink
                                color_hover: #FFFFFF
                                color_down: #FFFFFF
                                bg_color_hover: #E81123
                                bg_color_down: #F1707A
                            }
                        }
                    }
                }
                // Own the IME inset here. Android uses adjustNothing so the OS
                // does not also shrink the surface — that double-count hid the
                // transcript and made the keyboard dance on scroll.
                body +: {
                    // One screen shows at a time; the shrunk call lies over it.
                    flow: Overlay
                    keyboard_resize: true
                    identity_view := Panel{
                        draw_bg.color: look.page
                        width: Fill
                        height: Fill
                        flow: Down
                        spacing: 0
                        padding: Inset{
                            top: (mod.widgets.SAFE_INSET_PAD_TOP)
                            bottom: (mod.widgets.SAFE_INSET_PAD_BOTTOM)
                            left: (mod.widgets.SAFE_INSET_PAD_LEFT)
                            right: (mod.widgets.SAFE_INSET_PAD_RIGHT)
                        }
                        unlock_scroll := VScroll{
                            spacing: 16
                            padding: Inset{left: 20. right: 20. top: 28. bottom: 28.}
                            align: Center
                            // One column: title + form share width so unlock chrome stays centered.
                            // apply_shell_layout clamps identity_column to ≤360.
                            identity_column := View{
                                width: Fill
                                height: Fit
                                flow: Down
                                spacing: 16
                                align: Center
                            identity_copy := View{
                                width: Fill
                                height: Fit
                                flow: Down
                                spacing: 10
                                align: Center
                                on_render: ||{
                                    // Fit + parent align:Center so the brand sits on the same axis as the form.
                                    Selectable{
                                        width: Fit
                                        text: "GhalBol"
                                        draw_text.color: look.ink
                                        draw_text.text_style.font_size: 30
                                    }
                                    // Fill width + label_align:Center — layout align alone leaves wrapped ink left.
                                    hint_label := Selectable{
                                        width: Fill
                                        height: Fit
                                        label_align: Center
                                        text: state.hint
                                        draw_text.color: look.soft
                                        draw_text.max_lines: 1000000
                                    }
                                    if state.problem != ""
                                        problem_label := Selectable{
                                            width: Fill
                                            height: Fit
                                            label_align: Center
                                            text: state.problem
                                            draw_text.color: look.stop
                                            draw_text.max_lines: 6
                                        }
                                    if state.status != ""
                                        status_label := Selectable{
                                            width: Fill
                                            height: Fit
                                            label_align: Center
                                            text: state.status
                                            draw_text.color: look.faint
                                            draw_text.max_lines: 4
                                        }
                                    if state.algo_line != ""
                                        algo_label := Selectable{
                                            width: Fit
                                            height: Fit
                                            text: state.algo_line
                                            draw_text.color: look.accent
                                        }
                                    for i, row in state.accounts {
                                        // The page is centred, and would move the row's sign too.
                                        View{
                                            width: Fill
                                            height: Fit
                                            flow: Down
                                            MenuRow{
                                                sign: row.sign
                                                margin: 0
                                                draw_bg.color: look.card
                                                text: row.name
                                                on_click: ||{
                                                    mod.state.account = row.id
                                                    mod.state.account_gen = mod.state.account_gen + 1
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            identity_form := View{
                                width: Fill
                                height: Fit
                                flow: Down
                                spacing: 14
                                align: Center
                            password_row := View{
                                width: Fill
                                height: Fit
                                flow: Right
                                spacing: 8
                                align: Align{y: 0.5}
                                password_input := Field{
                                    empty_text: "Password"
                                    is_password: true
                                    width: Fill
                                    height: Fit
                                }
                                password_eye := IconBtn{ text: "\u{f06e}" }
                            }
                            // A new password is typed twice: nobody can reset a mistyped one.
                            again_row := View{
                                visible: false
                                width: Fill
                                height: Fit
                                flow: Right
                                spacing: 8
                                align: Align{y: 0.5}
                                again_input := Field{
                                    empty_text: "Confirm new password"
                                    is_password: true
                                    width: Fill
                                    height: Fit
                                }
                                again_eye := IconBtn{ text: "\u{f06e}" }
                            }
                            secret_row := View{
                                width: Fill
                                height: Fit
                                flow: Right
                                spacing: 8
                                align: Align{y: 0.5}
                                secret_input := Field{
                                    empty_text: "Private key hex"
                                    is_password: true
                                    width: Fill
                                    height: Fit
                                }
                                secret_eye := IconBtn{ text: "\u{f06e}" }
                            }
                            unlock_button := StackPrimaryBtn{ text: "Continue" }
                            // Only while an identity is made or imported: before the first message.
                            terms_row := View{
                                width: Fill
                                height: Fit
                                flow: Down
                                spacing: 8
                                align: Center
                                terms_agree_lbl := Selectable{
                                    width: Fill
                                    height: Fit
                                    label_align: Center
                                    text: ""
                                    draw_text.color: look.soft
                                    draw_text.max_lines: 6
                                }
                                View{
                                    width: Fill
                                    height: Fit
                                    flow: Right{wrap: true}
                                    spacing: 8
                                    align: Align{x: 0.5}
                                    setup_terms_button := LinkBtn{ text: "" }
                                    setup_privacy_button := LinkBtn{ text: "" }
                                }
                            }
                            only_back_button := StackSecondaryBtn{ text: "" visible: false }
                            biometric_button := StackSecondaryBtn{ text: "Unlock with fingerprint" visible: false }
                            use_file_button := StackSecondaryBtn{ text: "Use my account file" }
                            delete_export_button := StackSecondaryBtn{ text: "" visible: false }
                            mode_button := StackSecondaryBtn{ text: "Import an existing key" }
                            other_account_button := StackSecondaryBtn{ text: "" visible: false }
                            advanced_button := StackSecondaryBtn{ text: "Advanced" visible: false }
                            own_key_button := StackSecondaryBtn{ text: "" visible: false }
                            new_account_button := StackSecondaryBtn{ text: "Start with a new account" visible: false }
                            block_by_key_button := StackStopBtn{ margin: Inset{top: 40.} text: "" visible: false }
                            // Full-width HScroll — never stack these as Fill-width Down rows
                            // (that removes horizontal pan on Android).
                            algo_row := HScroll{
                                width: Fill
                                spacing: 6
                                padding: Inset{left: 0. right: 0. top: 20. bottom: 20.}
                                algo_secp := BarChip{
                                    padding: Inset{left: 10. right: 10. top: 0. bottom: 0.}
                                    text: "secp256k1  [on]"
                                    width: Fit
                                    draw_bg.color: look.mine
                                    draw_bg.color_hover: look.mine_hover
                                    draw_bg.color_down: look.mine_down
                                    draw_bg.color_focus: look.mine
                                    on_click: ||{
                                        mod.state.algo = "secp256k1"
                                        mod.state.algo_gen = mod.state.algo_gen + 1
                                        ui.algo_secp.set_text("secp256k1  [on]")
                                        ui.algo_ed.set_text("ed25519")
                                        ui.algo_p256.set_text("ecdsa-p256")
                                        ui.algo_secp.draw_bg.color = look.mine
                                        ui.algo_secp.draw_bg.color_hover = look.mine_hover
                                        ui.algo_secp.draw_bg.color_down = look.mine_down
                                        ui.algo_secp.draw_bg.color_focus = look.mine
                                        ui.algo_ed.draw_bg.color = look.card
                                        ui.algo_ed.draw_bg.color_hover = look.hover
                                        ui.algo_ed.draw_bg.color_down = look.down
                                        ui.algo_ed.draw_bg.color_focus = look.card
                                        ui.algo_p256.draw_bg.color = look.card
                                        ui.algo_p256.draw_bg.color_hover = look.hover
                                        ui.algo_p256.draw_bg.color_down = look.down
                                        ui.algo_p256.draw_bg.color_focus = look.card
                                        ui.identity_copy.render()
                                    }
                                }
                                algo_ed := BarChip{
                                    padding: Inset{left: 10. right: 10. top: 0. bottom: 0.}
                                    text: "ed25519"
                                    width: Fit
                                    on_click: ||{
                                        mod.state.algo = "ed25519"
                                        mod.state.algo_gen = mod.state.algo_gen + 1
                                        ui.algo_secp.set_text("secp256k1")
                                        ui.algo_ed.set_text("ed25519  [on]")
                                        ui.algo_p256.set_text("ecdsa-p256")
                                        ui.algo_ed.draw_bg.color = look.mine
                                        ui.algo_ed.draw_bg.color_hover = look.mine_hover
                                        ui.algo_ed.draw_bg.color_down = look.mine_down
                                        ui.algo_ed.draw_bg.color_focus = look.mine
                                        ui.algo_secp.draw_bg.color = look.card
                                        ui.algo_secp.draw_bg.color_hover = look.hover
                                        ui.algo_secp.draw_bg.color_down = look.down
                                        ui.algo_secp.draw_bg.color_focus = look.card
                                        ui.algo_p256.draw_bg.color = look.card
                                        ui.algo_p256.draw_bg.color_hover = look.hover
                                        ui.algo_p256.draw_bg.color_down = look.down
                                        ui.algo_p256.draw_bg.color_focus = look.card
                                        ui.identity_copy.render()
                                    }
                                }
                                algo_p256 := BarChip{
                                    padding: Inset{left: 10. right: 10. top: 0. bottom: 0.}
                                    text: "ecdsa-p256"
                                    width: Fit
                                    on_click: ||{
                                        mod.state.algo = "ecdsa-p256"
                                        mod.state.algo_gen = mod.state.algo_gen + 1
                                        ui.algo_secp.set_text("secp256k1")
                                        ui.algo_ed.set_text("ed25519")
                                        ui.algo_p256.set_text("ecdsa-p256  [on]")
                                        ui.algo_p256.draw_bg.color = look.mine
                                        ui.algo_p256.draw_bg.color_hover = look.mine_hover
                                        ui.algo_p256.draw_bg.color_down = look.mine_down
                                        ui.algo_p256.draw_bg.color_focus = look.mine
                                        ui.algo_secp.draw_bg.color = look.card
                                        ui.algo_secp.draw_bg.color_hover = look.hover
                                        ui.algo_secp.draw_bg.color_down = look.down
                                        ui.algo_secp.draw_bg.color_focus = look.card
                                        ui.algo_ed.draw_bg.color = look.card
                                        ui.algo_ed.draw_bg.color_hover = look.hover
                                        ui.algo_ed.draw_bg.color_down = look.down
                                        ui.algo_ed.draw_bg.color_focus = look.card
                                        ui.identity_copy.render()
                                    }
                                }
                            }
                            // Well apart from the buttons people use every day.
                            delete_button := StackStopBtn{ margin: Inset{top: 40.} text: "Delete identity on this device" }
                            }
                            }
                        }
                    }
                    hub_view := Panel{
                        visible: false
                        draw_bg.color: look.bar
                        flow: Down
                        padding: Inset{
                            top: (mod.widgets.SAFE_INSET_PAD_TOP)
                            bottom: (mod.widgets.SAFE_INSET_PAD_BOTTOM)
                            left: (mod.widgets.SAFE_INSET_PAD_LEFT)
                            right: (mod.widgets.SAFE_INSET_PAD_RIGHT)
                        }
                        hub_body := View{
                            width: Fill
                            height: Fill
                            flow: Right
                        nav_rail := SolidView{
                            show_bg: true
                            draw_bg.color: look.page
                            width: 176
                            height: Fill
                            flow: Down
                            spacing: 8
                            padding: Inset{top: 0. bottom: 14. left: 12. right: 12.}
                            // In a low window: gone when the peers need its room (`low_window.rs`).
                            rail_name := HeadRow{
                                padding: Inset{left: 12. right: 0. top: 0. bottom: 0.}
                                Label{
                                    text: "GhalBol"
                                    padding: 0
                                    draw_text.color: look.brand_ink
                                    draw_text.text_style.font_size: 15
                                    width: Fill
                                    max_lines: 1
                                    text_overflow: Ellipsis
                                }
                            }
                            // Peers are roots (go_peer). Idle+active Overlay — paint from hub_tab.
                            // They scroll where the height is too small for them; Lock stays below.
                            rail_tabs := VScroll{
                            spacing: 8
                            padding: 0
                            rail_chats_slot := View{
                                width: Fill height: Fit flow: Overlay
                                tab_chats := RailTab{ text: "Chats" }
                                tab_chats_on := RailTabOn{ text: "Chats" visible: false }
                                NavMarkSlot{ mark_chats := NavMark{ text: "\u{f086}" } }
                            }
                            rail_contacts_slot := View{
                                width: Fill height: Fit flow: Overlay
                                tab_contacts := RailTab{ text: "Contacts" }
                                tab_contacts_on := RailTabOn{ text: "Contacts" visible: false }
                                NavMarkSlot{ mark_contacts := NavMark{ text: "\u{f500}" } }
                            }
                            rail_invite_slot := View{
                                width: Fill height: Fit flow: Overlay
                                tab_invite := RailTab{ text: "Invite" }
                                tab_invite_on := RailTabOn{ text: "Invite" visible: false }
                                NavMarkSlot{ mark_invite := NavMark{ text: "\u{f234}" } }
                            }
                            rail_settings_slot := View{
                                width: Fill height: Fit flow: Overlay
                                tab_settings := RailTab{ text: "Settings" }
                                tab_settings_on := RailTabOn{ text: "Settings" visible: false }
                                NavMarkSlot{ mark_settings := NavMark{ text: "\u{f013}" } }
                            }
                            }
                            rail_lock_slot := View{
                                width: Fill height: Fit flow: Overlay
                                lock_button := RailTab{ text: "Lock" }
                                NavMarkSlot{ mark_lock := NavMark{ text: "\u{f023}" } }
                            }
                        }
                        rail_divider := SolidView{
                            show_bg: true
                            draw_bg.color: look.line
                            width: 1
                            height: Fill
                        }
                        chats_pane := View{
                            width: Fill
                            height: Fill
                            flow: Right
                            roster_col := SolidView{
                                show_bg: true
                                draw_bg.color: look.card
                                width: 400
                                height: Fill
                                flow: Down
                                spacing: 0
                                // Stack title ABOVE a full-width ActionBar. Putting title +
                                // actions in one `flow: Right` row on Android gives the
                                // scroller a leftover width and kills horizontal pan — never
                                // again nest HScroll beside the title on narrow chrome.
                                roster_bar := SolidView{
                                    show_bg: true
                                    draw_bg.color: look.page
                                    width: Fill
                                    height: Fit
                                    flow: Down
                                    spacing: 0
                                    roster_title_row := HeadRow{
                                        Label{
                                            text: "GhalBol"
                                            padding: 0
                                            draw_text.color: look.ink
                                            draw_text.text_style.font_size: 17
                                            width: Fill
                                            max_lines: 1
                                            text_overflow: Ellipsis
                                        }
                                    }
                                    roster_actions := ActionBar{
                                        width: Fill
                                        new_chat_button := BarChip{ text: "New chat" }
                                        invite_button := BarChip{ text: "Invite" }
                                        join_button := BarChip{ text: "Join" }
                                        scan_button := BarChip{ text: "Scan" }
                                        delivery_button := BarChip{ text: "Delivery" }
                                        hub_lock_button := BarChip{ text: "Lock" }
                                    }
                                }
                                own_block_line := SolidView{
                                    visible: false
                                    show_bg: true
                                    draw_bg.color: look.told
                                    width: Fill
                                    height: Fit
                                    padding: Inset{left: 14. right: 14. top: 10. bottom: 10.}
                                    own_block_lbl := Label{
                                        width: Fill
                                        flow: Right{wrap: true}
                                        text: ""
                                        draw_text.color: look.stop
                                        draw_text.text_style.font_size: 13
                                    }
                                }
                                roster_head := SolidView{
                                    show_bg: true
                                    draw_bg.color: look.card
                                    width: Fill
                                    height: Fit
                                    padding: Inset{left: 16. right: 16. top: 12. bottom: 12.}
                                    flow: Down
                                    spacing: 10
                                    // A newer version can be had (`App::show_update`).
                                    update_row := View{
                                        visible: false
                                        width: Fill
                                        height: Fit
                                        flow: Right
                                        spacing: 4
                                        align: Align{y: 0.5}
                                        update_lbl := Selectable{
                                            width: Fill
                                            text: ""
                                        }
                                        update_button := Go{ text: "" }
                                        update_aside_button := ClearBtn{}
                                    }
                                    // The app was not running for a while (`App::show_off_time`).
                                    off_row := View{
                                        visible: false
                                        width: Fill
                                        height: Fit
                                        flow: Right
                                        spacing: 4
                                        align: Align{y: 0.5}
                                        off_button := HubDestBtn{
                                            text: ""
                                            draw_bg.color: look.mine
                                            draw_bg.color_hover: look.mine_hover
                                            draw_bg.color_down: look.mine_down
                                            draw_bg.color_focus: look.mine
                                        }
                                        off_aside_button := ClearBtn{}
                                    }
                                    // On one line in a low, wide window (`low_window.rs`).
                                    roster_tools := View{
                                    width: Fill
                                    height: Fit
                                    flow: Down
                                    spacing: 10
                                    search_box := View{
                                        width: Fill
                                        height: Fit
                                        flow: Overlay
                                        align: Align{x: 1.0 y: 0.5}
                                        search_input := Field{
                                            empty_text: "Search…"
                                            width: Fill
                                            padding: Inset{left: 16. right: 48. top: 13. bottom: 13.}
                                        }
                                        // Only while something is written (`show_search_clear`).
                                        search_clear := ClearBtn{ visible: false }
                                    }
                                    // Which chats the list shows (`app_chat_list.rs`).
                                    roster_filters := HScroll{
                                        // As tall as its buttons: a bar would lie on them.
                                        scroll_bars.scroll_bar_x.bar_size: 0.0
                                        width: Fill
                                        height: 44
                                        padding: 0
                                        spacing: 8
                                        // In a low window: opens the search field in place of the strip.
                                        low_search := IconBtn{ visible: false text: "\u{f002}" draw_text.text_style.font_size: 15 }
                                        filter_all := BarChip{ text: "" }
                                        filter_unread := BarChip{ text: "" }
                                        filter_turn := BarChip{ text: "" }
                                        // The person's own categories (`app_categories.rs`).
                                        filter_own := View{
                                            width: Fit
                                            height: Fit
                                            flow: Right
                                            spacing: 8
                                            on_render: ||{
                                                // Without any child the buttons drawn before would stay.
                                                if state.chat_categories.len() == 0 { View{ width: 0 height: 0 } }
                                                for i, row in state.chat_categories {
                                                    BarChip{
                                                        text: row.name
                                                        draw_bg.color: if row.on { look.mine } else { look.card }
                                                        draw_bg.color_hover: if row.on { look.mine_hover } else { look.hover }
                                                        draw_bg.color_down: if row.on { look.mine_down } else { look.down }
                                                        draw_bg.color_focus: if row.on { look.mine } else { look.card }
                                                        on_click: ||{
                                                            mod.state.category = row.id
                                                            mod.state.category_gen = mod.state.category_gen + 1
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        // In a low window the shortcuts of `roster_actions` stand here.
                                        low_line := SolidView{
                                            visible: false
                                            show_bg: true
                                            draw_bg.color: look.line
                                            width: 1
                                            height: 24
                                        }
                                        low_new_chat := BarChip{ visible: false text: "New chat" }
                                        low_invite := BarChip{ visible: false text: "Invite" }
                                        low_join := BarChip{ visible: false text: "Join" }
                                        low_scan := BarChip{ visible: false text: "Scan" }
                                        low_delivery := BarChip{ visible: false text: "Delivery" }
                                        low_lock := BarChip{ visible: false text: "Lock" }
                                    }
                                    }
                                }
                                // Stable ids — Splash on_render empty branch kept the first
                                // title when the list stayed empty and only the copy changed
                                // ("No chats yet" ↔ "No matches"). Rust set_text + set_visible.
                                roster_empty_block := View{
                                    width: Fill
                                    height: Fit
                                    flow: Down
                                    spacing: 12
                                    padding: 28
                                    align: Center
                                    visible: false
                                    roster_empty_title_lbl := Selectable{
                                        width: Fill
                                        height: Fit
                                        label_align: Center
                                        text: "No chats yet"
                                        draw_text.color: look.ink
                                        draw_text.text_style.font_size: 18
                                        draw_text.max_lines: 2
                                    }
                                    roster_empty_body_lbl := Selectable{
                                        width: Fill
                                        height: Fit
                                        label_align: Center
                                        text: "Scan a QR or paste an invitation to start a chat."
                                        draw_text.color: look.soft
                                        draw_text.text_style.font_size: 13
                                        draw_text.max_lines: 4
                                    }
                                }
                                roster_list := VScroll{
                                    spacing: 6
                                    padding: Inset{left: 8. right: 8. top: 8. bottom: 12.}
                                    // Container owns the press (rows have no cursor/Button): a
                                    // drag scrolls, a tap opens. Index matches state.roster.
                                    on_item_tap: |index|{
                                        if index >= state.roster.len() { return }
                                        let row = state.roster[index]
                                        mod.state.selected_pk = row.pk
                                        mod.state.selected_mid = row.mid
                                        mod.state.open_gen = mod.state.open_gen + 1
                                        ui.chat_log.render()
                                    }
                                    on_render: ||{
                                        // Rows only — empty copy lives in roster_empty_block.
                                        // Without any child the list would keep the rows drawn before.
                                        if state.roster.len() == 0 { View{ width: Fill height: 0 } }
                                        // One child for each row: `on_item_tap` counts them.
                                        if state.your_turn == "1" { for i, row in state.roster {
                                            View{
                                                width: Fill
                                                height: Fit
                                                flow: Down
                                                spacing: 0
                                                padding: 0
                                                RosterRow{
                                                    avatar.initial.text: row.initial
                                                    body.title.text: row.title
                                                    body.status.text: row.status
                                                    body.status.visible: row.status != ""
                                                    body.last.missed.visible: row.missed == "1"
                                                    body.last.words.preview.text: row.preview
                                                    side.muted.visible: row.muted == "1"
                                                    side.chip.visible: row.mark != ""
                                                    side.chip.label.text: row.mark
                                                    side.badge.visible: row.unread != "0"
                                                    side.badge.count.text: row.unread
                                                }
                                                BarChip{
                                                    text: state.t_no_reply
                                                    margin: Inset{left: 68. bottom: 8.}
                                                    on_click: ||{
                                                        mod.state.answered = row.pk
                                                        mod.state.answered_gen = mod.state.answered_gen + 1
                                                    }
                                                }
                                            }
                                        } }
                                        else for i, row in state.roster {
                                            // Open room = green wash, unread = blue wash with a
                                            // count badge (Flutter roster chrome).
                                            if row.mid != ""
                                                FoundRow{
                                                    top.title.text: row.title
                                                    top.at.text: row.at
                                                    preview.text: row.preview
                                                }
                                            else if row.pk == state.selected_pk
                                                RosterRow{
                                                    draw_bg.color: look.mine
                                                    avatar.draw_bg.color: look.mine_down
                                                    avatar.initial.text: row.initial
                                                    body.title.text: row.title
                                                    body.status.text: row.status
                                                    body.status.visible: row.status != ""
                                                    body.last.missed.visible: row.missed == "1"
                                                    body.last.words.preview.text: row.preview
                                                    side.muted.visible: row.muted == "1"
                                                    side.chip.visible: row.mark != ""
                                                    side.chip.label.text: row.mark
                                                    side.badge.visible: row.unread != "0"
                                                    side.badge.count.text: row.unread
                                                }
                                            else if row.unread != "0"
                                                RosterRow{
                                                    draw_bg.color: look.fresh
                                                    avatar.draw_bg.color: look.fresh_mark
                                                    avatar.initial.draw_text.color: look.link
                                                    avatar.initial.text: row.initial
                                                    body.title.text: row.title
                                                    body.title.draw_text.color: look.link
                                                    body.status.text: row.status
                                                    body.status.visible: row.status != ""
                                                    body.last.missed.visible: row.missed == "1"
                                                    body.last.words.preview.text: row.preview
                                                    body.last.words.preview.draw_text.color: look.ink
                                                    side.muted.visible: row.muted == "1"
                                                    side.chip.visible: row.mark != ""
                                                    side.chip.label.text: row.mark
                                                    side.badge.visible: true
                                                    side.badge.count.text: row.unread
                                                }
                                            else
                                                RosterRow{
                                                    avatar.initial.text: row.initial
                                                    body.title.text: row.title
                                                    body.status.text: row.status
                                                    body.status.visible: row.status != ""
                                                    body.last.missed.visible: row.missed == "1"
                                                    body.last.words.preview.text: row.preview
                                                    side.muted.visible: row.muted == "1"
                                                    side.chip.visible: row.mark != ""
                                                    side.chip.label.text: row.mark
                                                    side.badge.visible: false
                                                }
                                        }
                                    }
                                }
                            }
                            // Drag it to share out the width (`pane_divider.rs`).
                            chat_divider := PaneDivider{ visible: false }
                            chat_col := SolidView{
                                show_bg: true
                                draw_bg.color: look.chat
                                width: Fill
                                height: Fill
                                flow: Down
                                spacing: 0
                                // One row: back, name, buttons. A long name is shortened.
                                chat_bar := SolidView{
                                    show_bg: true
                                    draw_bg.color: look.page
                                    width: Fill
                                    height: Fit
                                    flow: Down
                                    spacing: 0
                                    chat_title_row := HeadRow{
                                        chat_back_button := IconBtn{ text: "\u{f060}" visible: false }
                                        chat_title_label := Label{
                                            text: "" // `show_chat_title`
                                            padding: 0
                                            draw_text.color: look.ink
                                            draw_text.text_style.font_size: 17
                                            width: Fill
                                            max_lines: 1
                                            text_overflow: Ellipsis
                                        }
                                        // "Show only this chat" (`app_only_chat.rs`).
                                        only_unlock_button := Quiet{
                                            visible: false
                                            text: ""
                                            padding: Inset{left: 16. right: 16. top: 10. bottom: 10.}
                                        }
                                        // The calls only where the chat is wide (`show_chat_bar`); the menu has them always.
                                        call_button := IconBtn{ text: "\u{f095}" }
                                        video_button := IconBtn{ text: "\u{f03d}" }
                                        chat_menu_button := IconBtn{ text: "\u{f142}" }
                                    }
                                    // The account of this chat, or the own one, is blocked for good.
                                    chat_block_line := SolidView{
                                        visible: false
                                        show_bg: true
                                        draw_bg.color: look.told
                                        width: Fill
                                        height: Fit
                                        padding: Inset{left: 14. right: 14. top: 10. bottom: 10.}
                                        chat_block_lbl := Label{
                                            width: Fill
                                            flow: Right{wrap: true}
                                            text: ""
                                            draw_text.color: look.stop
                                            draw_text.text_style.font_size: 13
                                        }
                                    }
                                    // Contact-trust banner (DESIGN.md § Contact trust): shown only
                                    // while the open peer is `is_known: false`. Add / Block here;
                                    // ack policy is untouched — this is chrome only.
                                    trust_banner := SolidView{
                                        visible: false
                                        show_bg: true
                                        draw_bg.color: look.told
                                        width: Fill
                                        height: Fit
                                        // Below each other: beside long buttons the words would have no room left.
                                        flow: Down
                                        padding: Inset{left: 14. right: 10. top: 8. bottom: 4.}
                                        trust_text_lbl := Label{
                                            width: Fill
                                            flow: Right{wrap: true}
                                            text: "You have not added this person yet."
                                            draw_text.color: look.ink
                                            draw_text.text_style.font_size: 13
                                        }
                                        View{
                                            width: Fill
                                            height: Fit
                                            flow: Right
                                            spacing: 8
                                            align: Align{x: 1.0 y: 0.5}
                                            trust_add_button := Quiet{
                                                text: "Add"
                                                padding: Inset{left: 14. right: 14. top: 8. bottom: 8.}
                                                draw_text.color: look.accent
                                                draw_text.color_hover: look.accent
                                                draw_text.color_down: look.accent
                                                draw_text.color_focus: look.accent
                                            }
                                            trust_block_button := Quiet{
                                                text: "Block"
                                                padding: Inset{left: 14. right: 14. top: 8. bottom: 8.}
                                                draw_text.color: look.stop
                                                draw_text.color_hover: look.stop
                                                draw_text.color_down: look.stop
                                                draw_text.color_focus: look.stop
                                            }
                                        }
                                    }
                                    // The pinned message; a tap goes to it.
                                    pinned_button := Quiet{
                                        visible: false
                                        width: Fill
                                        height: Fit
                                        padding: Inset{left: 20. right: 20. top: 11. bottom: 11.}
                                        margin: 0
                                        align: Align{x: 0 y: 0.5}
                                        label_walk: Walk{width: Fill, height: Fit}
                                        grab_key_focus: false
                                        draw_bg.border_radius: 0.0
                                        draw_bg.color: look.pinned
                                        draw_bg.border_size: 0.0
                                        draw_text.color: look.soft_deep
                                        draw_text.max_lines: 1
                                        draw_text.text_overflow: Ellipsis
                                        draw_text.text_style.font_size: 13
                                    }
                                }
                                // Flutter `_hubChatRoomPopupMenu` — toggled by ⋮. As tall as its rows,
                                // but never taller than the room below the bar: then it scrolls.
                                chat_menu := SolidView{
                                    visible: false
                                    scroll_bars: ScrollBars{
                                        show_scroll_x: false
                                        show_scroll_y: true
                                        scroll_bar_y.drag_scrolling: true
                                    }
                                    show_bg: true
                                    draw_bg.color: look.card
                                    width: Fill
                                    height: Fit{max: FitBound.Rel{base: Base.Unused, factor: 1.0}}
                                    flow: Down
                                    spacing: 0
                                    padding: Inset{left: 8. right: 8. top: 4. bottom: 8.}
                                    menu_call_button := MenuRow{ sign: "\u{f095}" text: "Voice call" }
                                    menu_video_button := MenuRow{ sign: "\u{f03d}" text: "Video call" }
                                    menu_live_button := MenuRow{ sign: "\u{f519}" visible: false text: "" }
                                    menu_add_button := MenuRow{ sign: "\u{f234}" text: "Add contact" }
                                    menu_rename_button := MenuRow{ sign: "\u{f304}" visible: false text: "" }
                                    menu_share_button := MenuRow{ sign: "\u{f1e0}" visible: false text: "" }
                                    menu_categories_button := MenuRow{ sign: "\u{f02b}" visible: false text: "" }
                                    menu_key_button := MenuRow{ sign: "\u{f084}" text: "" }
                                    // This contact only; the switch in Settings covers everyone.
                                    menu_hide_address := View{
                                        visible: false
                                        width: Fill
                                        height: Fit
                                        flow: Down
                                        padding: Inset{left: 16. right: 16. top: 4. bottom: 8.}
                                        contact_hide_address_switch := Switch{ text: "Hide my address" }
                                        contact_hide_address_warning_lbl := WarningText{ text: "" }
                                    }
                                    // The times come into sight with a tap on "Mute messages".
                                    menu_mute_button := MenuRow{ sign: "\u{f1f6}" text: "" visible: false }
                                    menu_mute_times := View{
                                        visible: false
                                        width: Fill
                                        height: Fit
                                        flow: Down
                                        padding: Inset{left: 32.}
                                        mute_hours_button := MenuRow{ sign: "\u{f017}" text: "" }
                                        mute_week_button := MenuRow{ sign: "\u{f133}" text: "" }
                                        mute_always_button := MenuRow{ sign: "\u{f1f6}" text: "" }
                                    }
                                    menu_old_button := MenuRow{ sign: "\u{f1da}" text: "" visible: false }
                                    menu_block_button := MenuRow{ sign: "\u{f05e}" text: "Block" }
                                    menu_report_button := MenuRow{ sign: "\u{f024}" text: "" }
                                    menu_remove_button := MenuRowStop{ sign: "\u{f235}" visible: false text: "" }
                                    menu_only_button := MenuRow{ sign: "\u{f075}" text: "" }
                                    menu_lock_button := MenuRow{ sign: "\u{f023}" text: "Lock" }
                                }
                                chat_area := View{
                                    width: Fill
                                    height: Fill
                                    flow: Overlay
                                    chat_log := VScroll{
                                        spacing: 10
                                        padding: 16
                                        on_render: ||{
                                            // Labels, not Selectable: nothing in the scrolling log may
                                            // take key focus from the composer.
                                            // Label's own max_lines / text_overflow, not
                                            // draw_text.…: Label copies its own two fields
                                            // over draw_text on every draw.
                                            // A box of its own: `scroll_chat_by` reads the scroll position off its top.
                                            View{
                                                width: Fill
                                                height: Fit
                                                call_label := Label{
                                                    width: Fill
                                                    max_lines: 4
                                                    text_overflow: Ellipsis
                                                    text: state.call_line
                                                    draw_text.color: look.faint
                                                }
                                            }
                                            // Two statements (see roster_list): `if … else
                                            // for …` dropped this label, so an empty room and
                                            // a load error both showed a blank log.
                                            if state.lines.len() == 0 {
                                                Label{
                                                    width: Fill
                                                    text: state.transcript
                                                    draw_text.color: look.soft
                                                }
                                            }
                                            for i, line in state.lines {
                                                if line.day != "" {
                                                    DayMark{ chip.name.text: line.day }
                                                }
                                                // Outgoing (right) / inbound (left). Opposite-side
                                                // gutter (~48) so chips are not full-bleed; ticks +
                                                // caption live inside the bubble meta row (Flutter).
                                                if line.side == "out"
                                                    View{
                                                        width: Fill
                                                        height: Fit
                                                        flow: Right
                                                        align: Align{x: 1.0}
                                                        padding: Inset{left: 48. right: 8. top: 0. bottom: 0.}
                                                        margin: 0
                                                        if line.action == "photo"
                                                            PhotoBubble{
                                                                draw_bg.color: look.mine
                                                                photo.path: line.path
                                                                align.x: line.words_from
                                                                words.visible: line.words != ""
                                                                words.text: line.words
                                                                meta.caption.text: line.caption
                                                                meta.tick.visible: true
                                                                meta.tick.text: line.tick
                                                                if line.read == "1"
                                                                    meta.tick.draw_text.color: look.read
                                                                else if line.read == "failed"
                                                                    meta.tick.draw_text.color: look.failed
                                                                else
                                                                    meta.tick.draw_text.color: look.faint
                                                            }
                                                        else if line.action == "voice"
                                                            VoiceBubble{
                                                                draw_bg.color: look.mine
                                                                bar.path: line.path
                                                                bar.message_id: line.voice_mid
                                                                bar.duration_ms: line.voice_ms
                                                                meta.caption.text: line.caption
                                                                meta.tick.visible: true
                                                                meta.tick.text: line.tick
                                                                if line.read == "1"
                                                                    meta.tick.draw_text.color: look.read
                                                                else if line.read == "failed"
                                                                    meta.tick.draw_text.color: look.failed
                                                                else
                                                                    meta.tick.draw_text.color: look.faint
                                                            }
                                                        else if line.action != ""
                                                            View{
                                                                width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}
                                                                height: Fit
                                                                flow: Down
                                                                align: Align{x: 1.0}
                                                                spacing: 2
                                                                Bubble{
                                                                    width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}
                                                                    draw_bg.color: look.mine
                                                                    draw_bg.color_hover: look.mine_hover
                                                                    draw_bg.color_down: look.mine_down
                                                                    draw_bg.border_color: look.mine
                                                                    draw_text.color: look.ink
                                                                    text: line.body
                                                                    on_click: ||{
                                                                        mod.state.play_path = line.path
                                                                        mod.state.play_action = line.action
                                                                        mod.state.play_gen = mod.state.play_gen + 1
                                                                    }
                                                                }
                                                                View{
                                                                    width: Fit
                                                                    height: Fit
                                                                    flow: Right
                                                                    spacing: 4
                                                                    align: Align{x: 1.0 y: 0.5}
                                                                    Label{
                                                                        width: Fit{max: FitBound.Abs(240.)}
                                                                        flow: Right{wrap: true}
                                                                        max_lines: 4
                                                                        text: line.caption
                                                                        draw_text.color: look.faint
                                                                        draw_text.text_style.font_size: 11
                                                                    }
                                                                    if line.read == "1"
                                                                        Label{
                                                                            text: line.tick
                                                                            draw_text.color: look.read
                                                                            draw_text.text_style.font_size: 12
                                                                        }
                                                                    else if line.read == "failed"
                                                                        Label{
                                                                            text: line.tick
                                                                            draw_text.color: look.failed
                                                                            draw_text.text_style.font_size: 12
                                                                        }
                                                                    else
                                                                        Label{
                                                                            text: line.tick
                                                                            draw_text.color: look.faint
                                                                            draw_text.text_style.font_size: 12
                                                                        }
                                                                }
                                                            }
                                                        else if line.read == "1"
                                                            TextBubble{
                                                                draw_bg.color: look.mine
                                                                align.x: line.words_from
                                                                main.align.x: line.words_from
                                                                main.body.text: line.body
                                                                main.quote.visible: line.quote != ""
                                                                main.quote.who.text: line.quote_who
                                                                main.quote.words.text: line.quote
                                                                main.earlier.visible: line.earlier != ""
                                                                main.earlier.words.text: line.earlier
                                                                meta.caption.text: line.caption
                                                                meta.tick.visible: true
                                                                meta.tick.text: line.tick
                                                                meta.tick.draw_text.color: look.read
                                                            }
                                                        else if line.read == "failed"
                                                            TextBubble{
                                                                draw_bg.color: look.mine
                                                                align.x: line.words_from
                                                                main.align.x: line.words_from
                                                                main.body.text: line.body
                                                                main.quote.visible: line.quote != ""
                                                                main.quote.who.text: line.quote_who
                                                                main.quote.words.text: line.quote
                                                                main.earlier.visible: line.earlier != ""
                                                                main.earlier.words.text: line.earlier
                                                                meta.caption.text: line.caption
                                                                meta.tick.visible: true
                                                                meta.tick.text: line.tick
                                                                meta.tick.draw_text.color: look.failed
                                                            }
                                                        else
                                                            TextBubble{
                                                                draw_bg.color: look.mine
                                                                align.x: line.words_from
                                                                main.align.x: line.words_from
                                                                main.body.text: line.body
                                                                main.quote.visible: line.quote != ""
                                                                main.quote.who.text: line.quote_who
                                                                main.quote.words.text: line.quote
                                                                main.earlier.visible: line.earlier != ""
                                                                main.earlier.words.text: line.earlier
                                                                meta.caption.text: line.caption
                                                                meta.tick.visible: true
                                                                meta.tick.text: line.tick
                                                            }
                                                    }
                                                else
                                                    View{
                                                        width: Fill
                                                        height: Fit
                                                        flow: Right
                                                        align: Align{x: 0.0}
                                                        padding: Inset{left: 8. right: 48. top: 0. bottom: 0.}
                                                        margin: 0
                                                        if line.action == "photo"
                                                            PhotoBubble{
                                                                draw_bg.color: look.card
                                                                photo.path: line.path
                                                                align.x: line.words_from
                                                                words.visible: line.words != ""
                                                                words.text: line.words
                                                                meta.caption.text: line.caption
                                                                meta.tick.visible: false
                                                            }
                                                        else if line.action == "fetch"
                                                            View{
                                                                width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}
                                                                // Named, or the row keeps that of a text drawn here before.
                                                                padding: 0
                                                                height: Fit
                                                                flow: Down
                                                                spacing: 4
                                                                RoundedView{
                                                                    width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}
                                                                    height: Fit
                                                                    flow: Down
                                                                    spacing: 6
                                                                    // The widest a label can be leaves out padding on the right, but not its own margin.
                                                                    padding: Inset{left: 12. right: 0. top: 10. bottom: 8.}
                                                                    draw_bg.border_radius: 12.0
                                                                    draw_bg.border_size: 0.0
                                                                    draw_bg.color: look.card
                                                                    Label{
                                                                        margin: Inset{left: 0. right: 12. top: 0. bottom: 0.}
                                                                        width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}
                                                                        text: line.body
                                                                        draw_text.color: look.ink
                                                                        draw_text.text_style.font_size: 14
                                                                        max_lines: 2
                                                                        text_overflow: Ellipsis
                                                                    }
                                                                    if line.words != "" Label{
                                                                        padding: 0
                                                                        margin: Inset{left: 3. right: 12. top: 0. bottom: 0.}
                                                                        width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}
                                                                        flow: Right{wrap: true}
                                                                        text: line.words
                                                                        draw_text.color: look.ink
                                                                        draw_text.text_style.font_size: 15
                                                                        max_lines: 1000000
                                                                    }
                                                                    Label{
                                                                        margin: Inset{left: 0. right: 12. top: 0. bottom: 0.}
                                                                        width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}
                                                                        flow: Right{wrap: true}
                                                                        text: line.detail
                                                                        draw_text.color: look.faint
                                                                        draw_text.text_style.font_size: 12
                                                                        max_lines: 4
                                                                    }
                                                                    View{
                                                                        margin: Inset{left: 0. right: 12. top: 0. bottom: 0.}
                                                                        width: Fit
                                                                        height: Fit
                                                                        flow: Right
                                                                        spacing: 4
                                                                        align: Align{y: 0.5}
                                                                        if state.read_only == "" Bubble{
                                                                            width: Fit
                                                                            text: state.t_download
                                                                            padding: Inset{left: 12. right: 12. top: 8. bottom: 8.}
                                                                            on_click: ||{
                                                                                mod.state.play_path = line.path
                                                                                mod.state.play_action = "fetch"
                                                                                mod.state.play_gen = mod.state.play_gen + 1
                                                                            }
                                                                        }
                                                                        Label{
                                                                            text: line.caption
                                                                            draw_text.color: look.faint
                                                                            draw_text.text_style.font_size: 11
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                        else if line.action == "file"
                                                            View{
                                                                width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}
                                                                // Named, or the row keeps that of a text drawn here before.
                                                                padding: 0
                                                                height: Fit
                                                                flow: Down
                                                                spacing: 4
                                                                RoundedView{
                                                                    width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}
                                                                    height: Fit
                                                                    flow: Down
                                                                    spacing: 6
                                                                    // The widest a label can be leaves out padding on the right, but not its own margin.
                                                                    padding: Inset{left: 12. right: 0. top: 10. bottom: 8.}
                                                                    draw_bg.border_radius: 12.0
                                                                    draw_bg.border_size: 0.0
                                                                    draw_bg.color: look.card
                                                                    Label{
                                                                        margin: Inset{left: 0. right: 12. top: 0. bottom: 0.}
                                                                        width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}
                                                                        text: line.body
                                                                        draw_text.color: look.ink
                                                                        draw_text.text_style.font_size: 14
                                                                        max_lines: 2
                                                                        text_overflow: Ellipsis
                                                                    }
                                                                    if line.words != "" Label{
                                                                        padding: 0
                                                                        margin: Inset{left: 3. right: 12. top: 0. bottom: 0.}
                                                                        width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}
                                                                        flow: Right{wrap: true}
                                                                        text: line.words
                                                                        draw_text.color: look.ink
                                                                        draw_text.text_style.font_size: 15
                                                                        max_lines: 1000000
                                                                    }
                                                                    Label{
                                                                        margin: Inset{left: 0. right: 12. top: 0. bottom: 0.}
                                                                        width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}
                                                                        flow: Right{wrap: true}
                                                                        text: line.detail
                                                                        draw_text.color: look.faint
                                                                        draw_text.text_style.font_size: 12
                                                                        max_lines: 4
                                                                    }
                                                                    View{
                                                                        margin: Inset{left: 0. right: 12. top: 0. bottom: 0.}
                                                                        width: Fit
                                                                        height: Fit
                                                                        flow: Right
                                                                        spacing: 4
                                                                        if state.read_only == "" Bubble{
                                                                            width: Fit
                                                                            text: state.t_open
                                                                            padding: Inset{left: 12. right: 12. top: 8. bottom: 8.}
                                                                            on_click: ||{
                                                                                mod.state.play_path = line.path
                                                                                mod.state.play_action = "file"
                                                                                mod.state.play_gen = mod.state.play_gen + 1
                                                                            }
                                                                        }
                                                                        if state.read_only == "" Bubble{
                                                                            width: Fit
                                                                            text: state.t_save
                                                                            padding: Inset{left: 12. right: 12. top: 8. bottom: 8.}
                                                                            on_click: ||{
                                                                                mod.state.play_path = line.path
                                                                                mod.state.play_action = "save"
                                                                                mod.state.play_gen = mod.state.play_gen + 1
                                                                            }
                                                                        }
                                                                        Label{
                                                                            text: line.caption
                                                                            draw_text.color: look.faint
                                                                            draw_text.text_style.font_size: 11
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                        else if line.action == "voice"
                                                            VoiceBubble{
                                                                draw_bg.color: look.card
                                                                bar.path: line.path
                                                                bar.message_id: line.voice_mid
                                                                bar.duration_ms: line.voice_ms
                                                                meta.caption.text: line.caption
                                                                meta.tick.visible: false
                                                            }
                                                        else if line.action != ""
                                                            View{
                                                                width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}
                                                                // Named, or the row keeps that of a text drawn here before.
                                                                padding: 0
                                                                height: Fit
                                                                flow: Down
                                                                spacing: 2
                                                                Bubble{
                                                                    width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}
                                                                    draw_bg.color: look.card
                                                                    draw_bg.color_hover: look.bar
                                                                    draw_bg.color_down: look.hover
                                                                    draw_bg.border_color: look.card
                                                                    draw_text.color: look.ink
                                                                    text: line.body
                                                                    on_click: ||{
                                                                        mod.state.play_path = line.path
                                                                        mod.state.play_action = line.action
                                                                        mod.state.play_gen = mod.state.play_gen + 1
                                                                    }
                                                                }
                                                                Label{
                                                                    text: line.caption
                                                                    draw_text.color: look.faint
                                                                    draw_text.text_style.font_size: 11
                                                                }
                                                            }
                                                        else
                                                            TextBubble{
                                                                align.x: line.words_from
                                                                main.align.x: line.words_from
                                                                main.body.text: line.body
                                                                main.quote.visible: line.quote != ""
                                                                main.quote.who.text: line.quote_who
                                                                main.quote.words.text: line.quote
                                                                main.earlier.visible: line.earlier != ""
                                                                main.earlier.words.text: line.earlier
                                                                meta.caption.text: line.caption
                                                                meta.tick.visible: false
                                                            }
                                                    }
                                                if line.reactions != "" {
                                                    if line.side == "out"
                                                        ReactionRow{ align: Align{x: 1.0} chip.faces.text: line.reactions }
                                                    else
                                                        ReactionRow{ chip.faces.text: line.reactions }
                                                }
                                            }
                                        }
                                    }
                                    // What came of something the person did (`paint_chat_notice`).
                                    View{
                                        width: Fill
                                        height: Fill
                                        flow: Down
                                        align: Align{x: 0.5 y: 1.0}
                                        padding: Inset{left: 14. right: 14. bottom: 12.}
                                        notice_box := RoundedView{
                                            visible: false
                                            width: Fit
                                            height: Fit
                                            flow: Down
                                            padding: Inset{left: 14. right: 14. top: 8. bottom: 8.}
                                            draw_bg.border_radius: 16.0
                                            draw_bg.border_size: 0.0
                                            draw_bg.color: look.notice
                                            notice_lbl := Label{
                                                padding: 0
                                                // `paint_chat_notice` sets the most it can be: Base.Line would leave out the
                                                // room on the right, and long lines would be cut.
                                                width: Fit{max: FitBound.Abs(260.0)}
                                                max_lines: 4
                                                text_overflow: Ellipsis
                                                text: ""
                                                draw_text.color: #FFFFFF
                                                draw_text.text_style.font_size: 13
                                            }
                                        }
                                        error_box := RoundedView{
                                            visible: false
                                            width: Fit
                                            height: Fit
                                            flow: Down
                                            padding: Inset{left: 14. right: 14. top: 8. bottom: 8.}
                                            draw_bg.border_radius: 16.0
                                            draw_bg.border_size: 0.0
                                            draw_bg.color: #B3261E
                                            error_lbl := Label{
                                                padding: 0
                                                width: Fit{max: FitBound.Abs(260.0)}
                                                max_lines: 4
                                                text_overflow: Ellipsis
                                                text: ""
                                                draw_text.color: #FFFFFF
                                                draw_text.text_style.font_size: 13
                                            }
                                        }
                                    }
                                    View{
                                        width: Fill
                                        height: Fill
                                        align: Align{x: 1.0 y: 1.0}
                                        padding: Inset{right: 14. bottom: 12.}
                                        // Shown while scrolled up; see `sync_newest_button`.
                                        newest_button := BarChip{ text: "" visible: false }
                                    }
                                }
                                // Options for one message (hold it, or right-click), in the place
                                // of the composer so that the message itself stays in sight. They
                                // scroll when they would leave no room for it.
                                message_menu := SolidView{
                                    visible: false
                                    scroll_bars: ScrollBars{
                                        show_scroll_x: false
                                        show_scroll_y: true
                                        scroll_bar_y.drag_scrolling: true
                                    }
                                    show_bg: true
                                    draw_bg.color: look.card
                                    width: Fill
                                    height: Fit{max: FitBound.Rel{base: Base.Unused, factor: 0.8}}
                                    flow: Down
                                    padding: Inset{left: 8. right: 8. top: 8. bottom: 8.}
                                    // The message they are for.
                                    message_words := Label{
                                        width: Fill
                                        padding: Inset{left: 20. right: 20. top: 2. bottom: 8.}
                                        text: ""
                                        draw_text.color: look.soft
                                        draw_text.text_style.font_size: 13
                                        max_lines: 1
                                        text_overflow: Ellipsis
                                    }
                                    // What "Not signed" means, for a message that is not.
                                    message_unsigned := Label{
                                        visible: false
                                        width: Fill
                                        flow: Right{wrap: true}
                                        padding: Inset{left: 20. right: 20. top: 0. bottom: 8.}
                                        text: ""
                                        draw_text.color: look.soft
                                        draw_text.text_style.font_size: 13
                                    }
                                    // Asked to remove an own message: what the other person will see.
                                    message_told := Label{
                                        visible: false
                                        width: Fill
                                        flow: Right{wrap: true}
                                        padding: Inset{left: 20. right: 20. top: 0. bottom: 8.}
                                        text: ""
                                        draw_text.color: look.soft
                                        draw_text.text_style.font_size: 13
                                    }
                                    // Rendered apart from the panel: a render applies the declared
                                    // `visible: false` again.
                                    message_choices := View{
                                        width: Fill
                                        height: Fit
                                        flow: Down
                                        on_render: ||{
                                            // An empty `for` would keep the faces drawn before.
                                            if state.message_faces.len() > 0 { View{
                                                width: Fill
                                                height: Fit
                                                flow: Right
                                                spacing: 2
                                                align: Align{x: 0.5 y: 0.5}
                                                for i, face in state.message_faces {
                                                    if face.mine == "1"
                                                        IconBtn{
                                                            width: 40
                                                            text: face.text
                                                            draw_text.text_style.font_size: 20
                                                            draw_bg.color: look.mine_hover
                                                            on_click: ||{
                                                                mod.state.option = "react" + face.text
                                                                mod.state.option_gen = mod.state.option_gen + 1
                                                            }
                                                        }
                                                    else
                                                        IconBtn{
                                                            width: 40
                                                            text: face.text
                                                            draw_text.text_style.font_size: 20
                                                            on_click: ||{
                                                                mod.state.option = "react" + face.text
                                                                mod.state.option_gen = mod.state.option_gen + 1
                                                            }
                                                        }
                                                }
                                                IconBtn{
                                                    width: 40
                                                    text: "\u{2b}"
                                                    on_click: ||{
                                                        mod.state.option = "more_faces"
                                                        mod.state.option_gen = mod.state.option_gen + 1
                                                    }
                                                }
                                            } }
                                            for i, row in state.message_options {
                                                if row.risky == "1"
                                                    MenuRowStop{
                                                        sign: row.sign
                                                        text: row.label
                                                        padding: Inset{left: 20. right: 20. top: 12. bottom: 12.}
                                                        on_click: ||{
                                                            mod.state.option = row.action
                                                            mod.state.option_gen = mod.state.option_gen + 1
                                                        }
                                                    }
                                                else
                                                    MenuRow{
                                                        sign: row.sign
                                                        text: row.label
                                                        padding: Inset{left: 20. right: 20. top: 12. bottom: 12.}
                                                        on_click: ||{
                                                            mod.state.option = row.action
                                                            mod.state.option_gen = mod.state.option_gen + 1
                                                        }
                                                    }
                                            }
                                        }
                                    }
                                }
                                // Every emoji, in the place of the options (`emoji_grid.rs`).
                                emoji_panel := SolidView{
                                    visible: false
                                    show_bg: true
                                    draw_bg.color: look.card
                                    width: Fill
                                    height: Fit
                                    flow: Down
                                    padding: Inset{left: 8. right: 8. top: 6. bottom: 0.}
                                    emoji_kinds := mod.widgets.EmojiGrid{ kinds: true }
                                    emoji_scroll := VScroll{
                                        height: Fit{max: FitBound.Rel{base: Base.Unused, factor: 0.6}}
                                        padding: Inset{left: 0. right: 0. top: 4. bottom: 8.}
                                        emoji_grid := mod.widgets.EmojiGrid{}
                                    }
                                }
                                // In the place of the composer while only this chat may be seen.
                                only_bar := SolidView{
                                    visible: false
                                    show_bg: true
                                    draw_bg.color: look.bar
                                    width: Fill
                                    height: Fit
                                    padding: Inset{left: 16. right: 16. top: 14. bottom: 14.}
                                    only_line := Label{
                                        width: Fill
                                        flow: Right{wrap: true}
                                        text: ""
                                        draw_text.color: look.soft
                                        draw_text.text_style.font_size: 13
                                    }
                                }
                                // Messenger-dense chrome (Telegram/WhatsApp): ~40px icons, tight
                                // gutters, field max ~4 lines then scrolls — not a growing slab.
                                composer_bar := SolidView{
                                    show_bg: true
                                    draw_bg.color: look.bar
                                    width: Fill
                                    height: Fit
                                    flow: Down
                                    spacing: 4
                                    padding: Inset{left: 4. right: 4. top: 4. bottom: 4.}
                                    older_button := BarChip{ text: "Older messages" visible: false }
                                    // "Live" (`app_live.rs`).
                                    live_bar := RoundedView{
                                        visible: false
                                        width: Fill
                                        height: Fit
                                        flow: Down
                                        spacing: 4
                                        padding: Inset{left: 12. right: 2. top: 2. bottom: 4.}
                                        draw_bg.border_size: 0.0
                                        draw_bg.border_radius: 10.0
                                        draw_bg.color: look.live
                                        View{
                                            width: Fill
                                            height: Fit
                                            flow: Right
                                            spacing: 6
                                            align: Align{y: 0.5}
                                            View{
                                                width: Fill
                                                height: Fit
                                                flow: Down
                                                spacing: 4
                                                live_line := Label{
                                                    width: Fill
                                                    flow: Right{wrap: true}
                                                    max_lines: 3
                                                    text_overflow: Ellipsis
                                                    text: ""
                                                    draw_text.color: look.live_ink
                                                    draw_text.text_style.font_size: 12
                                                }
                                                live_line_low := Label{
                                                    visible: false
                                                    width: Fill
                                                    max_lines: 1
                                                    text_overflow: Ellipsis
                                                    text: ""
                                                    draw_text.color: look.live_ink
                                                    draw_text.text_style.font_size: 12
                                                }
                                                live_words := Label{
                                                    visible: false
                                                    width: Fill
                                                    flow: Right{wrap: true}
                                                    max_lines: 6
                                                    text: ""
                                                    draw_text.color: look.ink
                                                    draw_text.text_style.font_size: 14
                                                }
                                                // One line, which `show_last_words` moves to its end.
                                                live_words_row := View{
                                                    visible: false
                                                    width: Fill
                                                    height: Fit
                                                    margin: Inset{left: 6}
                                                    live_words_low := Label{
                                                        width: Fit
                                                        padding: theme.mspace_v_1
                                                        flow: Right
                                                        text: ""
                                                        draw_text.color: look.ink
                                                        draw_text.text_style.font_size: 14
                                                    }
                                                }
                                            }
                                            live_agree_button := BarChip{ visible: false text: "" }
                                            live_end_button := IconBtn{
                                                width: 40
                                                height: 40
                                                text: "\u{f00d}"
                                                draw_text.text_style.font_size: 14
                                            }
                                        }
                                        live_talk_row := View{
                                            visible: false
                                            width: Fill
                                            height: Fit
                                            flow: Overlay
                                            margin: Inset{right: 10. bottom: 4.}
                                            live_talk_button := Quiet{
                                                visible: false
                                                width: Fill
                                                height: 40
                                                padding: 0
                                                draw_bg.border_radius: 20.0
                                                draw_text.text_style.font_family: WorldFonts
                                                text: ""
                                            }
                                            // Over the button, which goes on hearing the finger.
                                            live_microphone := RoundedView{
                                                visible: false
                                                width: Fill
                                                height: 40
                                                align: Center
                                                draw_bg.border_size: 0.0
                                                draw_bg.border_radius: 20.0
                                                draw_bg.color: #C62828
                                                live_microphone_line := Label{
                                                    width: Fit
                                                    text: ""
                                                    draw_text.color: #FFFFFF
                                                    draw_text.text_style.font_size: 12
                                                }
                                            }
                                        }
                                    }
                                    // The message being answered.
                                    reply_bar := RoundedView{
                                        visible: false
                                        width: Fill
                                        height: Fit
                                        flow: Right
                                        spacing: 6
                                        align: Align{y: 0.5}
                                        padding: Inset{left: 12. right: 2. top: 4. bottom: 4.}
                                        draw_bg.border_size: 0.0
                                        draw_bg.border_radius: 10.0
                                        draw_bg.color: look.card
                                        View{
                                            width: Fill
                                            height: Fit
                                            flow: Down
                                            spacing: 1
                                            reply_who := Label{
                                                width: Fill
                                                text: ""
                                                draw_text.color: look.link
                                                draw_text.text_style.font_size: 12
                                                max_lines: 1
                                                text_overflow: Ellipsis
                                            }
                                            reply_words := Label{
                                                width: Fill
                                                text: ""
                                                draw_text.color: look.soft
                                                draw_text.text_style.font_size: 13
                                                max_lines: 1
                                                text_overflow: Ellipsis
                                            }
                                        }
                                        reply_cancel_button := IconBtn{
                                            width: 40
                                            height: 40
                                            text: "\u{f00d}"
                                            draw_text.text_style.font_size: 14
                                        }
                                    }
                                    // A voice note being recorded, or waiting to be heard and sent
                                    // (`app_voice_note.rs`). While the finger is on the microphone the
                                    // lock stands right above it, and composer_row stays below.
                                    recording_bar := View{
                                        visible: false
                                        width: Fill
                                        height: Fit
                                        flow: Right
                                        spacing: 4
                                        align: Align{y: 0.5}
                                        record_lock_button := IconBtn{
                                            visible: false
                                            width: 40
                                            height: 40
                                            text: "\u{f09c}"
                                            draw_text.text_style.font_size: 16
                                            draw_text.color: look.link
                                        }
                                        record_discard_button := IconBtn{
                                            visible: false
                                            width: 40
                                            height: 40
                                            text: "\u{f1f8}"
                                            draw_text.text_style.font_size: 16
                                            draw_text.color: look.stop
                                            draw_text.color_hover: look.stop
                                            draw_text.color_down: look.stop
                                            draw_text.color_focus: look.stop
                                        }
                                        record_play_button := IconBtn{
                                            visible: false
                                            width: 40
                                            height: 40
                                            text: "\u{f04b}"
                                            draw_text.text_style.font_size: 16
                                            draw_text.color: look.link
                                            draw_text.color_hover: look.link
                                            draw_text.color_down: look.ink
                                            draw_text.color_focus: look.link
                                        }
                                        RoundedView{
                                            width: Fill
                                            height: 40
                                            flow: Right
                                            spacing: 8
                                            padding: Inset{left: 10. right: 10.}
                                            align: Align{y: 0.5}
                                            draw_bg.border_radius: 20.0
                                            draw_bg.border_size: 1.0
                                            draw_bg.border_color: look.line
                                            draw_bg.color: look.card
                                            record_dot := RoundedView{
                                                width: 8
                                                height: 8
                                                draw_bg.border_radius: 4.0
                                                draw_bg.border_size: 0.0
                                                draw_bg.color: #FF5252
                                            }
                                            record_timer_label := Label{
                                                text: "0:00"
                                                draw_text.color: look.ink
                                                draw_text.text_style.font_size: 14
                                            }
                                        }
                                        record_stop_button := IconBtn{
                                            visible: false
                                            width: 40
                                            height: 40
                                            text: "\u{f04d}"
                                            draw_text.text_style.font_size: 16
                                            draw_text.color: look.ink
                                            draw_text.color_hover: look.ink
                                            draw_text.color_down: look.link
                                            draw_text.color_focus: look.ink
                                        }
                                        record_send_button := IconGo{
                                            width: 40
                                            height: 40
                                            text: "\u{f1d8}"
                                            draw_text.text_style.font_size: 16
                                        }
                                    }
                                    // Icon | Fill field | Send — never HScroll long labels (that
                                    // squeezed the field into a vertical "M/e/s/s/a/g/e" pill).
                                    composer_row := View{
                                        width: Fill
                                        height: Fit
                                        flow: Right
                                        spacing: 4
                                        // Bottom-align icons when the field grows with wrapped lines.
                                        align: Align{y: 1.0}
                                        record_button := IconBtn{
                                            width: 40
                                            height: 40
                                            text: "\u{f130}"
                                            draw_text.text_style.font_size: 16
                                        }
                                        choose_file_button := IconBtn{
                                            width: 40
                                            height: 40
                                            text: "\u{f0c6}"
                                            draw_text.text_style.font_size: 16
                                        }
                                        // Multiline like Flutter — wrap needs Right{wrap:true}.
                                        // Desktop: Enter sends, Shift+Enter newline (submit_on_enter).
                                        // Android soft keyboard: never return_key_type:Send — that
                                        // replaces Enter with IME Send and kills newlines. Soft Enter
                                        // inserts newline; paper-plane IconGo sends.
                                        // Cap height so long drafts scroll inside the field.
                                        composer := Field{
                                            empty_text: "Message"
                                            width: Fill
                                            height: Fit{max: FitBound.Abs(100)}
                                            // One line is 40 tall, the height of the buttons beside it.
                                            padding: Inset{left: 12. right: 12. top: 8. bottom: 8.}
                                            draw_bg.border_radius: 20.0
                                            is_multiline: true
                                            submit_on_enter: true
                                            flow: Right{wrap: true}
                                        }
                                        // Only while nothing is written (`sync_camera_button`).
                                        camera_button := IconBtn{
                                            width: 40
                                            height: 40
                                            text: "\u{f030}"
                                            draw_text.text_style.font_size: 16
                                        }
                                        // Press (not click-up): IME reflow must not move the
                                        // hit target before FingerUp. grab_key_focus is off on IconGo.
                                        send_button := IconGo{
                                            width: 40
                                            height: 40
                                            text: "\u{f1d8}"
                                            draw_text.text_style.font_size: 16
                                        }
                                    }
                                }
                            }
                        }
                        contacts_pane := Panel{
                            visible: false
                            draw_bg.color: look.card
                            width: Fill
                            height: Fill
                            flow: Down
                            spacing: 0
                            align: Center
                            // ≤520 in apply_shell_layout — full-bleed HubDest rows on a 1920 desk are unreadable.
                            contacts_column := View{
                                width: Fill
                                height: Fill
                                flow: Down
                            contacts_scroll := VScroll{
                                spacing: 10
                                padding: 32
                                contacts_title_lbl := Selectable{
                                    text: "Contacts"
                                    draw_text.color: look.ink
                                    draw_text.text_style.font_size: 24
                                }
                                // Above the names: that list can be long. Side by side in a low window.
                                contacts_ways := View{
                                    width: Fill
                                    height: Fit
                                    flow: Down
                                    spacing: 10
                                    add_contact_button := HubDestBtn{ text: "Add contact" }
                                    categories_button := HubDestBtn{ text: "Categories" }
                                    blocked_button := HubDestBtn{ text: "Blocked contacts — people you blocked on this device" }
                                }
                                // Only when there are any.
                                contacts_filters := HScroll{
                                    visible: false
                                    // As tall as its buttons: a bar would lie on them.
                                    scroll_bars.scroll_bar_x.bar_size: 0.0
                                    width: Fill
                                    height: 44
                                    padding: 0
                                    contacts_own := View{
                                        width: Fit
                                        height: Fit
                                        flow: Right
                                        spacing: 8
                                        on_render: ||{
                                            // Without any child the buttons drawn before would stay.
                                            if state.contact_categories.len() == 0 { View{ width: 0 height: 0 } }
                                            for i, row in state.contact_categories {
                                                BarChip{
                                                    text: row.name
                                                    draw_bg.color: if row.on { look.mine } else { look.card }
                                                    draw_bg.color_hover: if row.on { look.mine_hover } else { look.hover }
                                                    draw_bg.color_down: if row.on { look.mine_down } else { look.down }
                                                    draw_bg.color_focus: if row.on { look.mine } else { look.card }
                                                    on_click: ||{
                                                        mod.state.category = row.id
                                                        mod.state.category_gen = mod.state.category_gen + 1
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                contacts_list := View{
                                    width: Fill
                                    height: Fit
                                    flow: Down
                                    spacing: 10
                                    on_render: ||{
                                        // Without any child the names drawn before would stay.
                                        if state.contacts.len() == 0 {
                                            Selectable{
                                                width: Fill
                                                text: state.contacts_none
                                                draw_text.color: look.soft
                                            }
                                        }
                                        for i, row in state.contacts {
                                            View{
                                                width: Fill
                                                height: Fit
                                                flow: Right
                                                spacing: 8
                                                align: Align{y: 0.5}
                                                PersonBtn{
                                                    text: row.name
                                                    on_click: ||{
                                                        mod.state.person = row.pk
                                                        mod.state.person_gen = mod.state.person_gen + 1
                                                    }
                                                }
                                                MarkChip{
                                                    visible: row.mark != ""
                                                    label.text: row.mark
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            }
                        }
                        invite_pane := Panel{
                            visible: false
                            draw_bg.color: look.card
                            width: Fill
                            height: Fill
                            flow: Down
                            spacing: 0
                            align: Center
                            invite_column := View{
                                width: Fill
                                height: Fill
                                flow: Down
                            invite_scroll := VScroll{
                                spacing: 10
                                padding: 32
                                invite_title_lbl := Selectable{
                                    text: "Invite"
                                    draw_text.color: look.ink
                                    draw_text.text_style.font_size: 24
                                }
                                invite_button_id := StackPrimaryBtn{ text: "Show QR invitation" }
                                ActionStack{
                                    invite_share_button := StackSecondaryBtn{ text: "Share invitation" visible: false }
                                    invite_copy_button := StackSecondaryBtn{ text: "Copy invitation link" }
                                }
                                invite_note_lbl := Selectable{
                                    width: Fill
                                    text: ""
                                    draw_text.color: look.soft
                                }
                                join_title_lbl := Selectable{
                                    text: "Join someone"
                                    draw_text.color: look.ink
                                    draw_text.text_style.font_size: 18
                                }
                                join_nav_button := HubDestBtn{ text: "Paste invitation link" }
                                scan_nav_button := HubDestBtn{ text: "Scan invitation QR with camera" }
                                scan_file_button := HubDestBtn{ text: "Join from QR picture — PNG or JPEG" }
                            }
                            }
                        }
                        settings_pane := Panel{
                            visible: false
                            draw_bg.color: look.card
                            width: Fill
                            height: Fill
                            flow: Down
                            spacing: 0
                            align: Center
                            settings_column := View{
                                width: Fill
                                height: Fill
                                flow: Down
                            settings_scroll := VScroll{
                                spacing: 14
                                padding: 32
                                settings_title_lbl := Selectable{
                                    text: "Settings"
                                    draw_text.color: look.ink
                                    draw_text.text_style.font_size: 24
                                }
                                display_name_title_lbl := Selectable{
                                    text: "Display name on invitations"
                                    draw_text.color: look.ink
                                    draw_text.text_style.font_size: 16
                                }
                                display_name_help_lbl := Selectable{
                                    width: Fill
                                    text: "Optional name guests see when they scan your QR. Saved on this device."
                                    draw_text.color: look.faint
                                }
                                display_name_input := Field{
                                    empty_text: "Your name (optional)"
                                    width: Fill
                                }
                                save_display_name_button := StackSecondaryBtn{ text: "Save display name" }
                                settings_note_lbl := Selectable{
                                    width: Fill
                                    text: ""
                                    draw_text.color: look.soft
                                }
                                hide_address_switch := Switch{ text: "Hide my address" }
                                hide_address_warning_lbl := WarningText{
                                    text: "This turns off direct (p2p) calls. Calls go through our server, so they may be slower. They stay encrypted."
                                }
                                call_voice_switch := Switch{ text: "" }
                                update_switch := Switch{ text: "" visible: false }
                                ringtone_button := HubDestBtn{ text: "" }
                                message_sound_button := HubDestBtn{ text: "" }
                                copies_button := HubDestBtn{ text: "Getting your account back" }
                                key_button := HubDestBtn{ text: "Show private key" }
                                export_button := HubDestBtn{ text: "" }
                                import_button := HubDestBtn{ text: "" }
                                password_button := HubDestBtn{ text: "Change password" }
                                account_block_button := HubDestBtn{ text: "" }
                                biometric_enable_button := HubDestBtn{ text: "Unlock with fingerprint" visible: false }
                                biometric_disable_button := StackSecondaryBtn{ text: "Turn off fingerprint" visible: false }
                                ask_button := HubDestBtn{ text: "" }
                                language_button := HubDestBtn{ text: "Language — display language for this app" }
                                background_button := HubDestBtn{ text: "" visible: false }
                                allow_button := HubDestBtn{ text: "" visible: false }
                                about_button := HubDestBtn{ text: "Availability and About" }
                                problem_button := HubDestBtn{ text: "" visible: false }
                                write_button := HubDestBtn{ text: "" }
                                help_button := HubDestBtn{ text: "" }
                                terms_button := HubDestBtn{ text: "" }
                                privacy_button := HubDestBtn{ text: "" }
                                licences_button := HubDestBtn{ text: "" }
                                // What most people never need.
                                expert_title_lbl := Selectable{
                                    text: "Advanced"
                                    draw_text.color: look.ink
                                    draw_text.text_style.font_size: 16
                                }
                                ActionStack{
                                    key_copy_button := StackSecondaryBtn{ text: "Copy public key" }
                                }
                                delivery_nav_button := HubDestBtn{ text: "Delivery storage" }
                                log_button := HubDestBtn{ text: "App log — session diagnostics" }
                                settings_update_button := HubDestBtn{ text: "" visible: false }
                                version_lbl := Selectable{
                                    text: ""
                                    draw_text.color: look.faint
                                }
                                logout_button := Stop{ text: "Log out" width: Fit }
                                settings_delete_button := Stop{ text: "Delete identity on this device" width: Fit }
                            }
                            }
                        }
                        }
                        bottom_nav := SolidView{
                            visible: false
                            show_bg: true
                            draw_bg.color: look.bar
                            width: Fill
                            height: Fit
                            flow: Right
                            spacing: 0
                            padding: Inset{left: 2. right: 2. top: 4. bottom: 4.}
                            bottom_nav_bar := NavBar{}
                        }
                    }
                    sheet_view := Panel{
                        visible: false
                        draw_bg.color: look.page
                        width: Fill
                        height: Fill
                        flow: Down
                        spacing: 0
                        padding: Inset{
                            left: 24.
                            right: 24.
                            top: (mod.widgets.SAFE_INSET_PAD_TOP + 20.)
                            bottom: (mod.widgets.SAFE_INSET_PAD_BOTTOM + 16.)
                        }
                        align: Center
                        // Clamped to ≤360 in apply_shell_layout (same as identity_column)
                        // so Save backup / Invite QR / language sheets stay centered on desk.
                        // In a low window the QR picture of an invitation stands here, beside the
                        // page instead of on it (`fit_sheet`).
                        invite_beside := SolidView{
                            visible: false
                            show_bg: true
                            draw_bg.color: #FFFFFF
                            width: Fit
                            height: Fit
                            padding: 18
                            invite_qr_beside := Image{
                                width: 280
                                height: 280
                            }
                        }
                        // The camera's picture of "Scan QR", for the same reason.
                        scan_beside := SolidView{
                            visible: false
                            show_bg: true
                            draw_bg.color: #0B1220
                            width: Fit
                            height: Fit
                            padding: 12
                            scan_preview_beside := Image{
                                width: 320
                                height: 240
                            }
                        }
                        sheet_column := View{
                            width: Fill
                            height: Fill
                            flow: Down
                            spacing: 12
                        sheet_back_row := View{
                            width: Fill
                            height: Fit
                            flow: Right
                            spacing: 14
                            align: Align{y: 0.5}
                            back_button := Quiet{ text: "Back" }
                            // Here where a field stands above the list.
                            people_title := Label{
                                visible: false
                                width: Fill
                                text: ""
                                draw_text.color: look.ink
                                draw_text.max_lines: 1
                                draw_text.text_overflow: Ellipsis
                                draw_text.text_style.font_family: WorldFonts
                                draw_text.text_style.font_size: 18
                            }
                        }
                        // Outside the scroller, so that it stays while the list below moves.
                        // In a row of its own: a text field can't be hidden (it has no `visible`).
                        people_search_row := View{
                            visible: false
                            width: Fill
                            height: Fit
                            people_search := Field{
                                empty_text: "Search contacts…"
                                width: Fill
                                height: Fit
                            }
                        }
                        sheet_scroll := VScroll{
                            spacing: 14
                            padding: Inset{left: 0. right: 0. top: 4. bottom: 12.}
                            // Over the contacts of one category.
                            category_box := View{
                                visible: false
                                width: Fill
                                height: Fit
                                flow: Right
                                spacing: 8
                                category_name_button := Quiet{ text: "" }
                                category_remove_button := Quiet{
                                    text: ""
                                    draw_text.color: look.stop
                                    draw_text.color_hover: look.stop
                                    draw_text.color_down: look.stop
                                    draw_text.color_focus: look.stop
                                }
                            }
                            sheet_copy := View{
                                width: Fill
                                height: Fit
                                flow: Down
                                spacing: 12
                                on_render: ||{
                                    if state.people_action != "choose"
                                        sheet_title := Selectable{
                                            width: Fill
                                            text: state.sheet_title
                                            draw_text.color: look.ink
                                            draw_text.text_style.font_size: 22
                                        }
                                    if state.people_action != "choose" || state.sheet_body != ""
                                        sheet_body := Selectable{
                                            width: Fill
                                            text: state.sheet_body
                                            draw_text.color: look.soft
                                        }
                                    // The name stands beside the button for the action, or is
                                    // itself the button that chooses the person.
                                    for i, row in state.people {
                                        if state.people_action == "choose"
                                            MenuRow{
                                                sign: row.sign
                                                margin: 0
                                                draw_text.max_lines: 1
                                                draw_bg.color: if row.on { look.mine } else { look.card }
                                                draw_bg.color_hover: if row.on { look.mine_hover } else { look.hover }
                                                text: row.name
                                                on_click: ||{
                                                    mod.state.person = row.pk
                                                    mod.state.person_gen = mod.state.person_gen + 1
                                                }
                                            }
                                        else
                                            View{
                                                width: Fill
                                                height: Fit
                                                flow: Right
                                                spacing: 8
                                                align: Align{y: 0.5}
                                                Label{
                                                    width: Fill
                                                    text: row.name
                                                    max_lines: 2
                                                    text_overflow: Ellipsis
                                                    draw_text.color: look.ink
                                                    draw_text.text_style.font_size: 14
                                                }
                                                Quiet{
                                                    text: state.people_action
                                                    on_click: ||{
                                                        mod.state.person = row.pk
                                                        mod.state.person_gen = mod.state.person_gen + 1
                                                    }
                                                }
                                            }
                                    }
                                    if state.languages.len() > 0
                                        for i, row in state.languages {
                                            if row.code == ""
                                                // A Label: a field keeps its text when the search
                                                // puts another region in its place.
                                                Label{
                                                    width: Fill
                                                    padding: Inset{left: 4. right: 4. top: 12. bottom: 4.}
                                                    text: row.name
                                                    draw_text.color: look.faint
                                                    draw_text.text_style.font_size: 12
                                                }
                                            else
                                                MenuRow{
                                                    sign: row.sign
                                                    margin: 0
                                                    draw_bg.color: if row.on { look.mine } else { look.card }
                                                    draw_bg.color_hover: if row.on { look.mine_hover } else { look.hover }
                                                    text: row.name
                                                    on_click: ||{
                                                        mod.state.lang_code = row.code
                                                        mod.state.lang_gen = mod.state.lang_gen + 1
                                                    }
                                                }
                                        }
                                    // Ringtones and message sounds: to listen to, and to choose.
                                    for i, row in state.sounds {
                                        View{
                                            width: Fill
                                            height: Fit
                                            flow: Right
                                            spacing: 8
                                            align: Align{y: 0.5}
                                            MenuRow{
                                                sign: row.sign
                                                margin: 0
                                                draw_bg.color: if row.on { look.mine } else { look.card }
                                                draw_bg.color_hover: if row.on { look.mine_hover } else { look.hover }
                                                text: row.name
                                                on_click: ||{
                                                    mod.state.sound = row.id
                                                    mod.state.sound_listen = "0"
                                                    mod.state.sound_gen = mod.state.sound_gen + 1
                                                }
                                            }
                                            if row.plays != ""
                                                IconBtn{
                                                    text: row.plays
                                                    on_click: ||{
                                                        mod.state.sound = row.id
                                                        mod.state.sound_listen = "1"
                                                        mod.state.sound_gen = mod.state.sound_gen + 1
                                                    }
                                                }
                                        }
                                    }
                                    // How often the password is asked: each choice with what it means.
                                    for i, row in state.asks {
                                        MenuRow{
                                            sign: row.sign
                                            margin: 0
                                            draw_bg.color: if row.on { look.mine } else { look.card }
                                            draw_bg.color_hover: if row.on { look.mine_hover } else { look.hover }
                                            text: row.name
                                            on_click: ||{
                                                mod.state.ask = row.id
                                                mod.state.ask_gen = mod.state.ask_gen + 1
                                            }
                                        }
                                        if row.about != ""
                                            Label{
                                                width: Fill
                                                flow: Right{wrap: true}
                                                max_lines: 1000000
                                                padding: Inset{left: 4. right: 4. top: 0. bottom: 8.}
                                                text: row.about
                                                draw_text.color: look.soft
                                                draw_text.text_style.font_size: 13
                                            }
                                    }
                                }
                            }
                            // A letter to us, and all of it to read before it goes out.
                            write_box := View{
                                visible: false
                                width: Fill
                                height: Fit
                                flow: Down
                                spacing: 14
                                write_input := Field{
                                    empty_text: ""
                                    width: Fill
                                    height: Fit{min: FitBound.Abs(120) max: FitBound.Abs(260)}
                                    is_multiline: true
                                    flow: Right{wrap: true}
                                }
                                CopyCard{
                                    write_log_switch := Switch{ text: "" }
                                    write_log_lbl := Selectable{
                                        text: ""
                                        draw_text.color: look.soft_deep
                                        draw_text.text_style.font_size: 13
                                    }
                                }
                                write_show_button := StackSecondaryBtn{ text: "" }
                                write_preview := CopyCard{
                                    visible: false
                                    write_preview_lbl := Selectable{
                                        text: ""
                                        draw_text.text_style.font_size: 12
                                    }
                                }
                            }
                            // Under the private key, once it is shown.
                            key_box := View{
                                visible: false
                                width: Fill
                                height: Fit
                                flow: Down
                                spacing: 12
                                key_text_copy_button := StackSecondaryBtn{ text: "" }
                                key_save_button := StackSecondaryBtn{ text: "" }
                            }
                            // Contacts for a new account: the two kinds of file.
                            contacts_box := View{
                                visible: false
                                width: Fill
                                height: Fit
                                flow: Down
                                spacing: 14
                                CopyCard{
                                    contacts_plain_lbl := Selectable{ text: "" }
                                    contacts_plain_button := StackSecondaryBtn{ text: "" }
                                }
                                CopyCard{
                                    contacts_locked_lbl := Selectable{ text: "" }
                                    contacts_locked_button := StackSecondaryBtn{ text: "" }
                                }
                            }
                            // Copies of the account: to choose from, and later in Settings.
                            copies_box := View{
                                visible: false
                                width: Fill
                                height: Fit
                                flow: Down
                                spacing: 14
                                google_card := CopyCard{
                                    google_know := CopyFact{}
                                    google_switch := Switch{ text: "" }
                                    // Text alone can't be hidden, so it sits in a view.
                                    google_kept := View{
                                        width: Fill
                                        height: Fit
                                        google_state_lbl := Selectable{ text: "" }
                                    }
                                    google_facts := View{
                                        width: Fill
                                        height: Fit
                                        flow: Down
                                        spacing: 12
                                        google_body_lbl := Selectable{ text: "" }
                                        google_need := CopyFact{}
                                        google_who := CopyFact{}
                                    }
                                }
                                file_card := CopyCard{
                                    file_switch := Switch{ text: "" }
                                    file_kept := View{
                                        width: Fill
                                        height: Fit
                                        flow: Down
                                        spacing: 8
                                        file_title_lbl := Selectable{ text: "" }
                                        file_state_lbl := Selectable{
                                            text: ""
                                            draw_text.color: look.soft_deep
                                        }
                                    }
                                    file_facts := View{
                                        width: Fill
                                        height: Fit
                                        flow: Down
                                        spacing: 12
                                        file_need := CopyFact{}
                                        file_who := CopyFact{}
                                        file_know := CopyFact{}
                                    }
                                    file_save_button := StackSecondaryBtn{ text: "" }
                                }
                                key_card := CopyCard{
                                    key_switch := Switch{ text: "" }
                                    key_kept := View{
                                        width: Fill
                                        height: Fit
                                        key_title_lbl := Selectable{ text: "" }
                                    }
                                    key_facts := View{
                                        width: Fill
                                        height: Fit
                                        flow: Down
                                        spacing: 12
                                        key_body_lbl := Selectable{ text: "" }
                                        key_who := CopyFact{}
                                        key_know := CopyFact{}
                                    }
                                    key_show_button := StackSecondaryBtn{ text: "" }
                                }
                                messages_card := CopyCard{
                                    messages_switch := Switch{ text: "" }
                                    messages_body_lbl := Selectable{
                                        text: ""
                                        draw_text.text_style.font_size: 13
                                    }
                                }
                                copies_note_lbl := Selectable{
                                    text: ""
                                    draw_text.color: look.soft_deep
                                }
                                copies_explain_button := StackSecondaryBtn{ text: "" }
                            }
                            invite_box := View{
                                visible: false
                                width: Fill
                                height: Fit
                                flow: Down
                                spacing: 12
                                // Above the picture, which holds the name. Only for a contact.
                                contact_name_box := View{
                                    visible: false
                                    width: Fill
                                    height: Fit
                                    contact_name_input := Field{
                                        empty_text: "Display name"
                                        width: Fill
                                        height: Fit
                                    }
                                }
                                invite_card := SolidView{
                                    show_bg: true
                                    draw_bg.color: #FFFFFF
                                    width: Fill
                                    height: Fit
                                    padding: 18
                                    align: Center
                                    invite_qr := Image{
                                        width: 280
                                        height: 280
                                    }
                                }
                                // Only for people who gave themselves a name.
                                invite_name_box := View{
                                    visible: false
                                    width: Fill
                                    height: Fit
                                    invite_name_switch := Switch{ text: "" }
                                }
                                ActionStack{
                                    other_app_button := StackSecondaryBtn{ text: "" visible: false }
                                    qr_link_button := StackSecondaryBtn{ text: "Copy link" visible: false }
                                    qr_copy_button := StackSecondaryBtn{ text: "Copy QR picture" visible: false }
                                    qr_save_button := StackSecondaryBtn{ text: "Save QR picture" visible: false }
                                }
                            }
                            scan_frame := SolidView{
                                visible: false
                                show_bg: true
                                draw_bg.color: #0B1220
                                width: Fill
                                height: Fit
                                padding: 12
                                align: Center
                                scan_preview := Image{
                                    width: 320
                                    height: 240
                                }
                            }
                            paste_row := View{
                                width: Fill
                                height: Fit
                                flow: Right
                                spacing: 8
                                align: Align{y: 0.5}
                                paste_input := Field{
                                    empty_text: "Invitation link"
                                    width: Fill
                                    height: Fit
                                }
                                paste_eye := IconBtn{ text: "\u{f06e}" visible: false }
                            }
                            // The fingerprint fills in the password that was forgotten.
                            forgot_here_button := StackSecondaryBtn{ text: "" visible: false }
                            pk_row := View{
                                width: Fill
                                height: Fit
                                flow: Right
                                spacing: 8
                                align: Align{y: 0.5}
                                pk_input := Field{
                                    empty_text: "Display name"
                                    width: Fill
                                    height: Fit
                                }
                                pk_eye := IconBtn{ text: "\u{f06e}" visible: false }
                            }
                            alias_row := View{
                                width: Fill
                                height: Fit
                                flow: Right
                                spacing: 8
                                align: Align{y: 0.5}
                                alias_input := Field{
                                    empty_text: "Display name"
                                    width: Fill
                                    height: Fit
                                }
                                alias_eye := IconBtn{ text: "\u{f06e}" visible: false }
                            }
                            status_row := View{
                                visible: false
                                width: Fill
                                height: Fit
                                flow: Right{wrap: true}
                                spacing: 10
                                status_available := Quiet{ text: "Available" }
                                status_busy := Quiet{ text: "Busy" }
                                status_away := Quiet{ text: "Away" }
                                status_call := Quiet{ text: "In a call" }
                                status_clear := Quiet{ text: "Clear" }
                            }
                        }
                        sheet_action := StackPrimaryBtn{ text: "Save" }
                        // In its place where the button takes something away (`takes_away`).
                        sheet_stop := StackStopBtn{ text: "" visible: false }
                        copies_none_button := StackSecondaryBtn{ text: "" visible: false }
                        keep_password_button := StackSecondaryBtn{ text: "" visible: false }
                        ask_here_button := StackSecondaryBtn{ text: "" visible: false }
                        }
                    }
                    // One photo of the chat, full screen, without leaving the app.
                    photo_view := SolidView{
                        visible: false
                        show_bg: true
                        draw_bg.color: #000000
                        width: Fill
                        height: Fill
                        flow: Down
                        padding: Inset{
                            top: (mod.widgets.SAFE_INSET_PAD_TOP)
                            bottom: (mod.widgets.SAFE_INSET_PAD_BOTTOM)
                            left: (mod.widgets.SAFE_INSET_PAD_LEFT)
                            right: (mod.widgets.SAFE_INSET_PAD_RIGHT)
                        }
                        View{
                            width: Fill
                            height: Fit
                            flow: Right
                            spacing: 8
                            padding: 10
                            align: Align{y: 0.5}
                            photo_back_button := IconBtn{ text: "\u{f060}" }
                            View{
                                width: Fill
                                height: Fit
                                flow: Down
                                photo_note := Label{
                                    width: Fill
                                    text: ""
                                    draw_text.color: #FFFFFF
                                    draw_text.text_style.font_size: 13
                                    max_lines: 2
                                    text_overflow: Ellipsis
                                    flow: Right{wrap: true}
                                }
                                // Never cut off: that the saved copy is not encrypted.
                                photo_note_more := Label{
                                    visible: false
                                    width: Fill
                                    text: ""
                                    draw_text.color: #FFFFFF
                                    draw_text.text_style.font_size: 13
                                    flow: Right{wrap: true}
                                }
                            }
                            photo_save_button := IconBtn{ text: "\u{f019}" }
                        }
                        photo_full := ChatPhoto{ full: true width: Fill height: Fill }
                    }
                    // What was picked to be sent, before it goes (`app_send_files.rs`).
                    // The camera of the chat (`app_camera.rs`): the buttons lie over the picture.
                    camera_view := SolidView{
                        visible: false
                        show_bg: true
                        draw_bg.color: #000000
                        width: Fill
                        height: Fill
                        flow: Overlay
                        padding: Inset{
                            top: (mod.widgets.SAFE_INSET_PAD_TOP)
                            bottom: (mod.widgets.SAFE_INSET_PAD_BOTTOM)
                            left: (mod.widgets.SAFE_INSET_PAD_LEFT)
                            right: (mod.widgets.SAFE_INSET_PAD_RIGHT)
                        }
                        View{
                            width: Fill
                            height: Fill
                            align: Center
                            camera_picture := Image{
                                visible: false
                                width: Fill
                                height: Fill
                                fit: ImageFit.Smallest
                            }
                        }
                        View{
                            width: Fill
                            height: Fill
                            padding: 24
                            align: Center
                            camera_says := Label{
                                width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}
                                flow: Right{wrap: true}
                                text: ""
                                draw_text.color: #FFFFFF
                                draw_text.text_style.font_size: 15
                            }
                        }
                        View{
                            width: Fill
                            height: Fill
                            flow: Down
                            // Dark behind the name: the picture may be white there.
                            SolidView{
                                show_bg: true
                                draw_bg.color: #00000080
                                width: Fill
                                height: Fit
                                flow: Right
                                spacing: 8
                                padding: 10
                                align: Align{y: 0.5}
                                camera_close := CallTool{ draw_bg.color: #00000000 text: "\u{f00d}" }
                                camera_to := Label{
                                    width: Fill
                                    text: ""
                                    draw_text.color: #FFFFFF
                                    draw_text.text_style.font_size: 15
                                    max_lines: 1
                                    text_overflow: Ellipsis
                                }
                            }
                            View{ width: Fill height: Fill }
                            View{
                                width: Fill
                                height: 104
                                flow: Overlay
                                align: Center
                                RoundedView{
                                    width: 76
                                    height: 76
                                    align: Center
                                    draw_bg.color: #00000060
                                    draw_bg.border_size: 4.0
                                    draw_bg.border_color: #FFFFFF
                                    draw_bg.border_radius: 37.0
                                    camera_shutter := CallTool{
                                        width: 60
                                        height: 60
                                        text: ""
                                        draw_bg.border_radius: 30.0
                                        draw_bg.color: #FFFFFF
                                        draw_bg.color_hover: #E6EBF2
                                        draw_bg.color_down: #9FB0C3
                                        draw_bg.color_focus: #FFFFFF
                                    }
                                }
                                View{
                                    width: Fill
                                    height: Fill
                                    align: Align{x: 1.0 y: 0.5}
                                    padding: Inset{right: 24.}
                                    camera_flip := CallTool{ width: 48 height: 48 draw_bg.color: #00000080 text: "\u{f2f1}" }
                                }
                            }
                        }
                    }
                    send_files_view := SolidView{
                        visible: false
                        show_bg: true
                        draw_bg.color: #000000
                        width: Fill
                        height: Fill
                        flow: Down
                        align: Align{x: 0.5}
                        padding: Inset{
                            top: (mod.widgets.SAFE_INSET_PAD_TOP)
                            bottom: (mod.widgets.SAFE_INSET_PAD_BOTTOM)
                            left: (mod.widgets.SAFE_INSET_PAD_LEFT)
                            right: (mod.widgets.SAFE_INSET_PAD_RIGHT)
                        }
                        View{
                            width: Fill
                            height: Fit
                            flow: Right
                            spacing: 8
                            padding: 10
                            align: Align{y: 0.5}
                            send_files_close := CallTool{ text: "\u{f00d}" }
                            View{
                                width: Fill
                                height: Fit
                                flow: Down
                                spacing: 2
                                send_files_to := Label{
                                    width: Fill
                                    text: ""
                                    draw_text.color: #FFFFFF
                                    draw_text.text_style.font_size: 15
                                    max_lines: 1
                                    text_overflow: Ellipsis
                                }
                                send_files_note := Label{
                                    width: Fill
                                    text: ""
                                    draw_text.color: #B8C4D2
                                    draw_text.text_style.font_size: 12
                                    max_lines: 2
                                    text_overflow: Ellipsis
                                    flow: Right{wrap: true}
                                }
                            }
                            send_files_remove := CallTool{ text: "\u{f1f8}" }
                        }
                        send_files_photo := ChatPhoto{ full: true width: Fill height: Fill }
                        send_files_card := View{
                            visible: false
                            width: Fill
                            height: Fill
                            flow: Down
                            spacing: 14
                            padding: 24
                            align: Center
                            Label{
                                text: "\u{f15b}"
                                draw_text.color: #FFFFFF
                                draw_text.text_style.font_size: 48
                                draw_text.text_style.font_family: WorldFonts
                            }
                            send_files_name := Label{
                                width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}
                                flow: Right{wrap: true}
                                text: ""
                                draw_text.color: #FFFFFF
                                draw_text.text_style.font_size: 15
                                max_lines: 4
                                text_overflow: Ellipsis
                            }
                        }
                        // Only with more than one of them. A render sets the view it fills back to
                        // what is written here, so another one is shown and hidden.
                        send_files_strip := View{
                            visible: false
                            width: Fill{max: 760}
                            height: Fit
                            send_files_row := HScroll{
                                width: Fill
                                height: 72
                                flow: Right
                                spacing: 6
                                padding: Inset{left: 10. right: 10. top: 8. bottom: 8.}
                                on_render: ||{
                                    for i, item in state.send_files {
                                        RoundedView{
                                            width: 56
                                            height: 56
                                            padding: 3
                                            draw_bg.border_size: 0.0
                                            draw_bg.border_radius: 11.0
                                            draw_bg.color: if item.on { #0183FB } else { #000000 }
                                            if item.photo
                                                ChatPhoto{ tile: true width: 50 height: 50 path: item.path }
                                            else
                                                CallTool{
                                                    width: 50
                                                    height: 50
                                                    draw_bg.border_radius: 9.0
                                                    text: "\u{f15b}"
                                                    on_click: ||{
                                                        mod.state.send_file = item.path
                                                        mod.state.send_file_gen = mod.state.send_file_gen + 1
                                                    }
                                                }
                                        }
                                    }
                                    if state.send_files.len() == 0 View{ width: 0 height: 0 }
                                }
                            }
                        }
                        View{
                            // A line of text wider than this is hard to read on a large screen.
                            width: Fill{max: 760}
                            height: Fit
                            flow: Right
                            spacing: 6
                            padding: 10
                            align: Align{y: 1.0}
                            send_files_add := CallTool{ width: 40 height: 40 text: "\u{f067}" }
                            send_files_caption := Field{
                                empty_text: "Message"
                                width: Fill
                                height: Fit{max: FitBound.Abs(100)}
                                padding: Inset{left: 12. right: 12. top: 8. bottom: 8.}
                                draw_bg.border_radius: 20.0
                                is_multiline: true
                                submit_on_enter: true
                                flow: Right{wrap: true}
                            }
                            // Pressed, like the one of the chat: the keyboard may move it.
                            send_files_go := IconGo{
                                width: 40
                                height: 40
                                text: "\u{f1d8}"
                                draw_text.text_style.font_size: 16
                            }
                        }
                    }
                    // The call. `call_stage` draws the pictures (`call_stage.rs`), on a voice call
                    // the avatar block takes their place; the bars lie over both and slide away.
                    // Shrunk, only the stage is left and the app below it stays in use.
                    call_view := View{
                        visible: false
                        new_batch: true
                        width: Fill
                        height: Fill
                        flow: Overlay
                        call_stage := CallStage{
                            padding: Inset{
                                top: (mod.widgets.SAFE_INSET_PAD_TOP)
                                bottom: (mod.widgets.SAFE_INSET_PAD_BOTTOM)
                                left: (mod.widgets.SAFE_INSET_PAD_LEFT)
                                right: (mod.widgets.SAFE_INSET_PAD_RIGHT)
                            }
                        }
                        call_front := View{
                            new_batch: true
                            width: Fill
                            height: Fill
                            flow: Overlay
                            call_peer_block := View{
                                width: Fill
                                height: Fill
                                flow: Down
                                align: Center
                                call_avatar := RoundedView{
                                    width: 128
                                    height: 128
                                    align: Center
                                    draw_bg.border_radius: 64.0
                                    draw_bg.border_size: 0.0
                                    draw_bg.color: #0183FB
                                    call_initial := Label{
                                        text: "?"
                                        draw_text.color: #FFFFFF
                                        draw_text.text_style.font_size: 44
                                    }
                                }
                            }
                            call_bars := View{
                                width: Fill
                                height: Fill
                                flow: Down
                                call_top := View{
                                    width: Fill
                                    height: Fit
                                    flow: Down
                                    padding: Inset{
                                        top: (mod.widgets.SAFE_INSET_PAD_TOP + 10)
                                        bottom: 10
                                        left: (mod.widgets.SAFE_INSET_PAD_LEFT + 10)
                                        right: (mod.widgets.SAFE_INSET_PAD_RIGHT + 10)
                                    }
                                    View{
                                        width: Fill
                                        height: Fit
                                        flow: Right
                                        spacing: 8
                                        align: Align{x: 0.0, y: 0.5}
                                        call_shrink_button := CallTool{ text: "\u{f078}" }
                                        call_peer_name := Label{
                                            width: Fill
                                            text: ""
                                            draw_text.color: #FFFFFF
                                            draw_text.text_style.font_size: 15
                                            max_lines: 1
                                            text_overflow: Ellipsis
                                        }
                                        call_layout_button := CallTool{ visible: false text: "\u{f0db}" }
                                        call_full_button := CallTool{ visible: false text: "\u{f065}" }
                                        flip_camera_button := CallTool{ visible: false text: "\u{e0d8}" }
                                    }
                                    // Under the buttons, not between them: on a phone they leave
                                    // too little room for these lines.
                                    View{
                                        width: Fill
                                        height: Fit
                                        flow: Right
                                        padding: Inset{left: 0. right: 4. top: 0. bottom: 0.}
                                        // The words begin where the name begins, beside the button.
                                        call_line_inset := View{ width: 49 height: 1 }
                                        View{
                                            width: Fill
                                            height: Fit
                                            flow: Down
                                            call_state_line := Label{
                                                width: Fill
                                                text: ""
                                                draw_text.color: #D5E0EE
                                                draw_text.text_style.font_size: 11
                                                flow: Right{wrap: true}
                                                max_lines: 2
                                                text_overflow: Ellipsis
                                            }
                                            // Which way the call goes. A tap says what it means.
                                            call_way_button := CallTool{
                                                visible: false
                                                width: Fit
                                                height: 30
                                                margin: Inset{left: 5. right: 0. top: 6. bottom: 0.}
                                                padding: Inset{left: 10. right: 10. top: 0. bottom: 0.}
                                                draw_bg.border_radius: 15.0
                                                draw_text.text_style.font_size: 10
                                                text: ""
                                            }
                                            call_way_about := Label{
                                                visible: false
                                                width: Fill
                                                margin: Inset{left: 0. right: 0. top: 6. bottom: 0.}
                                                text: ""
                                                draw_text.color: #FFFFFF
                                                draw_text.text_style.font_size: 10
                                                flow: Right{wrap: true}
                                            }
                                            call_error_line := Label{
                                                visible: false
                                                width: Fill
                                                text: ""
                                                draw_text.color: #FFB4AB
                                                draw_text.text_style.font_size: 11
                                                flow: Right{wrap: true}
                                                max_lines: 3
                                                text_overflow: Ellipsis
                                            }
                                        }
                                    }
                                }
                                View{ width: Fill height: Fill }
                                call_bottom := View{
                                    // A swiped button leaves its row.
                                    clip_x: false
                                    clip_y: false
                                    width: Fill
                                    height: Fit
                                    flow: Down
                                    align: Align{x: 0.5, y: 1.0}
                                    padding: Inset{
                                        top: 14
                                        bottom: (mod.widgets.SAFE_INSET_PAD_BOTTOM + 14)
                                        left: (mod.widgets.SAFE_INSET_PAD_LEFT + 8)
                                        right: (mod.widgets.SAFE_INSET_PAD_RIGHT + 8)
                                    }
                                    call_missing_sound := RoundedView{
                                        visible: false
                                        width: Fill{max: 460}
                                        height: Fit
                                        margin: Inset{left: 4. right: 4. top: 0. bottom: 12.}
                                        padding: Inset{left: 14. right: 14. top: 12. bottom: 12.}
                                        draw_bg.color: #FFD166
                                        draw_bg.border_radius: 10.0
                                        call_missing_sound_text := Label{
                                            width: Fill
                                            flow: Right{wrap: true}
                                            align: Align{x: 0.5, y: 0.0}
                                            text: ""
                                            draw_text.color: #1B1B1B
                                            draw_text.text_style.font_size: 11
                                        }
                                    }
                                    call_not_heard_button := Button{
                                        visible: false
                                        width: Fill{max: 460}
                                        height: Fit
                                        flow: Right{wrap: true}
                                        margin: Inset{left: 4. right: 4. top: 0. bottom: 12.}
                                        padding: Inset{left: 14. right: 14. top: 12. bottom: 12.}
                                        label_walk: Walk{width: Fill, height: Fit}
                                        grab_key_focus: false
                                        reset_hover_on_click: true
                                        draw_text.color: #1B1B1B
                                        draw_text.color_hover: #1B1B1B
                                        draw_text.color_down: #1B1B1B
                                        draw_text.text_style.font_size: 11
                                        draw_bg.border_radius: 10.0
                                        draw_bg.color: #FFD166
                                        draw_bg.color_hover: #FFD166
                                        draw_bg.color_down: #E5B94F
                                    }
                                    // Equal columns: every button fits the narrowest phone, and
                                    // End call keeps its place.
                                    call_actions := View{
                                        clip_x: false
                                        clip_y: false
                                        width: Fill{max: 460}
                                        height: Fit
                                        flow: Right
                                        spacing: 4
                                        mute_button := CallButton{ sign: "\u{f130}" }
                                        call_camera_button := CallButton{ sign: "\u{f03d}" }
                                        speaker_button := CallButton{ sign: "\u{f028}" }
                                        end_call_button := CallButton{
                                            sign: "\u{f3dd}"
                                            draw_bg +: { color: #E5383B }
                                        }
                                        accept_call_button := CallButton{
                                            visible: false
                                            sign: "\u{f095}"
                                            draw_bg +: { color: #1FA855 }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
