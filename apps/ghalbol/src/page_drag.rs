//! Scroll a page by touch from anywhere on it, also from its buttons and texts.
use crate::App;
use makepad_widgets::makepad_platform::event::TouchState;
use makepad_widgets::*;

/// Finger travel before a press becomes a scroll or a sideways movement.
const DRAG_START: f64 = 8.0;

/// Width at a page's right edge left to its scroll bar, which has its own drag.
const BAR_BAND: f64 = 10.0;

/// The pages that scroll up and down. Each path ends with the scroller, after the views it sits
/// in: a hidden view keeps the area it was last drawn with, so all of them must be visible.
const PAGES: [&[&[LiveId]]; 9] = [
    &[ids!(identity_view), ids!(unlock_scroll)],
    &[ids!(hub_view), ids!(chats_pane), ids!(roster_col), ids!(roster_list)],
    &[ids!(hub_view), ids!(chats_pane), ids!(chat_col), ids!(chat_menu)],
    &[ids!(hub_view), ids!(chats_pane), ids!(chat_col), ids!(message_menu)],
    &[ids!(hub_view), ids!(chats_pane), ids!(chat_col), ids!(chat_log)],
    &[ids!(hub_view), ids!(contacts_pane), ids!(contacts_scroll)],
    &[ids!(hub_view), ids!(invite_pane), ids!(invite_scroll)],
    &[ids!(hub_view), ids!(settings_pane), ids!(settings_scroll)],
    &[ids!(sheet_view), ids!(sheet_scroll)],
];

/// A finger on one of the [`PAGES`] whose direction is not known yet.
pub(crate) struct PageTouch {
    page: usize,
    uid: u64,
    start: DVec2,
    /// What had the keyboard before this press.
    focus: Area,
}

#[derive(Debug, PartialEq)]
enum Travel {
    Undecided,
    Scroll,
    Sideways,
}

fn travel_of(by: DVec2) -> Travel {
    if by.x.abs().max(by.y.abs()) < DRAG_START {
        Travel::Undecided
    } else if by.y.abs() > by.x.abs() {
        Travel::Scroll
    } else {
        Travel::Sideways
    }
}

impl App {
    fn page_at(&self, cx: &mut Cx, at: DVec2) -> Option<usize> {
        // The call lies over the pages.
        if self.call_holds_pointer(cx, at) || !self.open_photo.is_empty() {
            return None;
        }
        PAGES.iter().position(|path| {
            if !path.iter().all(|id| self.ui.widget(cx, id).visible()) {
                return false;
            }
            let mut rect = self.ui.widget(cx, path[path.len() - 1]).area().clipped_rect(cx);
            rect.size.x -= BAR_BAND;
            rect.contains(at)
        })
    }

    /// Let a finger that began on a button or a text scroll the page under it.
    ///
    /// A Makepad scroll view only follows a finger that *it* captured, and a button or a text
    /// captures the finger first. So the press waits: until the finger has moved far enough to
    /// tell, its small movements are kept from the widgets (a text would select). Up or down, the
    /// press is cancelled without a tap and the finger is handed to the page, which then scrolls
    /// and coasts as if it had been pressed itself. Sideways, or after a long press, the widget
    /// keeps the finger. Returns the event to dispatch in place of `event`, if it differs.
    pub(crate) fn page_drag(&mut self, cx: &mut Cx, event: &Event) -> Option<Event> {
        if let Event::LongPress(press) = event {
            self.page_touch.take_if(|touch| touch.uid == press.uid);
            return None;
        }
        let Event::TouchUpdate(update) = event else {
            return None;
        };
        for point in &update.touches {
            if matches!(point.state, TouchState::Start) {
                // A second finger is no scroll.
                self.page_touch = match self.page_touch {
                    Some(_) => None,
                    None => self.page_at(cx, point.abs).map(|page| PageTouch {
                        page,
                        uid: point.uid,
                        start: point.abs,
                        focus: cx.key_focus(),
                    }),
                };
            }
        }
        let touch = self.page_touch.as_ref()?;
        let index = update.touches.iter().position(|point| point.uid == touch.uid)?;
        let point = &update.touches[index];
        match point.state {
            TouchState::Start | TouchState::Stable => return None,
            TouchState::Stop => {
                self.page_touch = None;
                return None;
            }
            TouchState::Move => {}
        }
        let path = PAGES[touch.page];
        let page = self.ui.widget(cx, path[path.len() - 1]);
        let holder = cx.fingers.touch_capture_area(touch.uid);
        let Some(holder) = holder.filter(|&holder| holder != page.area()) else {
            // Nothing holds the finger, or the page has it already.
            self.page_touch = None;
            return None;
        };
        match travel_of(point.abs - touch.start) {
            Travel::Undecided => {
                let mut held = update.clone();
                held.touches[index].state = TouchState::Stable;
                return Some(Event::TouchUpdate(held));
            }
            Travel::Sideways => {
                self.page_touch = None;
                return None;
            }
            Travel::Scroll => {}
        }
        let touch = self.page_touch.take()?;
        self.strip_touch = None;

        // End the press far off the widget, so that it is no tap.
        let mut cancel = update.clone();
        cancel.touches = vec![update.touches[index].clone()];
        cancel.touches[0].state = TouchState::Stop;
        cancel.touches[0].abs = dvec2(touch.start.x, -10_000.0);
        self.ui.handle_event(cx, &Event::TouchUpdate(cancel), &mut Scope::empty());
        // The press may have opened the keyboard for a text field, or taken it from one.
        if cx.key_focus() != touch.focus {
            cx.set_key_focus(touch.focus);
        }

        // The page takes over from here. `handled` keeps its children from this press.
        if cx.switch_finger_capture(holder, page.area(), Area::Empty) {
            let mut press = update.clone();
            press.touches = vec![update.touches[index].clone()];
            press.touches[0].state = TouchState::Start;
            press.touches[0].handled.set(page.area());
            page.handle_event(cx, &Event::TouchUpdate(press), &mut Scope::empty());
        }
        None
    }

    /// Lift the finger or the mouse from the send button without closing the keyboard.
    ///
    /// A Makepad text field gives up the cursor when a press ends anywhere outside it. The message
    /// was sent when the press began, so its end is moved onto the message box. Returns the event
    /// to dispatch in place of `event`, if it differs.
    pub(crate) fn send_release(&self, cx: &Cx, event: &Event) -> Option<Event> {
        let composer = self.ui.text_input(cx, ids!(composer)).area();
        if !cx.has_key_focus(composer) {
            return None;
        }
        let send = self.ui.button(cx, ids!(send_button)).area();
        let rect = composer.clipped_rect(cx);
        let inside = rect.pos + rect.size * 0.5;
        match event {
            Event::TouchUpdate(update) => {
                let index = update.touches.iter().position(|point| {
                    matches!(point.state, TouchState::Stop)
                        && cx.fingers.touch_capture_area(point.uid) == Some(send)
                })?;
                let mut moved = update.clone();
                moved.touches[index].abs = inside;
                Some(Event::TouchUpdate(moved))
            }
            Event::MouseUp(up) if cx.fingers.is_area_captured(send) => {
                let mut moved = up.clone();
                moved.abs = inside;
                Some(Event::MouseUp(moved))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_scrolls_only_once_the_finger_clearly_moves_up_or_down() {
        assert_eq!(travel_of(dvec2(0.0, 0.0)), Travel::Undecided);
        assert_eq!(travel_of(dvec2(5.0, -7.9)), Travel::Undecided);
        assert_eq!(travel_of(dvec2(3.0, -9.0)), Travel::Scroll);
        assert_eq!(travel_of(dvec2(-3.0, 9.0)), Travel::Scroll);
        // A strip of buttons, a swipe on a message and the swipe back move sideways.
        assert_eq!(travel_of(dvec2(12.0, 6.0)), Travel::Sideways);
        assert_eq!(travel_of(dvec2(-9.0, 9.0)), Travel::Sideways);
    }
}
