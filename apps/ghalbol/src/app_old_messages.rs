//! Asking the other person for the messages of a chat, and answering such a question.
use makepad_widgets::*;
use ghalbol_core::host::{self, ChatLine, Question};
use crate::App;
use crate::i18n;
use crate::menu_row::MenuRowWidgetRefExt;

/// What stands beside the time of a question for old messages.
pub(crate) fn state_of(line: &ChatLine) -> Option<String> {
    Some(match line.question? {
        Question::Answered => i18n::tr("old_sent"),
        Question::Open if line.outgoing => i18n::tr("msg_old_waiting"),
        Question::Open if line.unsigned => return None,
        Question::Open => i18n::tr("old_tap"),
    })
}

impl App {
    pub(crate) fn on_old_messages_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        if self.ui.menu_row(cx, ids!(menu_old_button)).clicked(actions) {
            self.set_chat_menu_open(cx, false);
            self.open_page(cx, "old_ask");
        }
    }

    /// The other person asked with message `id`; nothing goes out before the button is pressed.
    pub(crate) fn open_question(&mut self, cx: &mut Cx, id: String) {
        self.question = id;
        self.open_page(cx, "old_send");
    }

    /// The sheet of `page`: "old_ask" or "old_send".
    pub(crate) fn show_old_messages_sheet(&mut self, cx: &mut Cx, page: &str) {
        self.sheet_peer = self.open_peer.clone();
        let who = host::list_roster(&self.namespace)
            .unwrap_or_default()
            .into_iter()
            .find(|r| crate::chat_helpers::peer_public_key_eq(&r.public_key_hex, &self.sheet_peer))
            .map(|r| r.title)
            .unwrap_or_default();
        let (title, body) = if page == "old_ask" { ("old_ask", "old_ask_body") } else { ("old_send", "old_send_body") };
        let title = i18n::tr(title);
        self.show_sheet(cx, page, &title, format!("{who}\n\n{}", i18n::tr(body)), &title);
    }

    /// The button of that sheet.
    pub(crate) fn answer_old_messages_sheet(&mut self, page: &str) -> Result<String, String> {
        if page == "old_ask" {
            host::ask_for_old_messages(&self.sheet_peer, &i18n::tr("old_ask_text"))?;
        } else {
            host::send_old_messages(&self.sheet_peer, &self.question)?;
        }
        Ok(String::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_signed_question_from_the_other_person_can_be_answered() {
        let line = |outgoing: bool, unsigned: bool, question| ChatLine {
            question,
            unsigned,
            ..crate::chat_helpers::bubble_tests::line(outgoing, "read", "Please send them")
        };
        assert_eq!(state_of(&line(false, false, None)), None);
        assert_eq!(state_of(&line(false, false, Some(Question::Open))), Some(i18n::tr("old_tap")));
        assert_eq!(state_of(&line(false, true, Some(Question::Open))), None);
        assert_eq!(state_of(&line(true, false, Some(Question::Open))), Some(i18n::tr("msg_old_waiting")));
        assert_eq!(state_of(&line(true, false, Some(Question::Answered))), Some(i18n::tr("old_sent")));
    }
}
