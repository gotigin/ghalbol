//! Several accounts on this device with the same password: the password screen asks which one to
//! open. See docs/IDENTITY.md § Forgotten password.
use ghalbol_core::host::AccountHere;
use makepad_widgets::*;

use crate::App;
use crate::bg_jobs;
use crate::chat_helpers::day_and_clock;
use crate::env_load::{splash_f64, splash_string};
use crate::i18n;
use crate::menu_row;

impl App {
    /// "Other account on this device": its password is asked for, unless one is typed already.
    pub(crate) fn ask_for_other_account(&mut self, cx: &mut Cx) {
        if bg_jobs::unlock_busy() {
            return;
        }
        self.pull_password(cx);
        self.other_account = true;
        self.show_identity_status(cx, "");
        self.push_identity_copy(cx);
        if !self.password.is_empty() {
            self.submit_unlock(cx);
        }
    }

    /// One row for each account to choose from. Without any the password screen is as usual.
    pub(crate) fn list_accounts(&mut self, cx: &mut Cx) {
        script_eval!(cx, {
            mod.state.accounts = []
            true
        });
        for account in &self.accounts {
            let (id, name) = (account.public_key_hex.clone(), row_text(account));
            script_eval!(cx, {
                mod.state.accounts.push({ id: #(id) name: #(name) sign: #(menu_row::NOT_CHOSEN) })
                true
            });
        }
    }

    pub(crate) fn open_tapped_account(&mut self, cx: &mut Cx) {
        let tapped = script_eval!(cx, { mod.state.account_gen });
        let tapped = splash_f64(cx, tapped);
        if tapped == self.seen_account || tapped == 0.0 {
            return;
        }
        self.seen_account = tapped;
        let id = script_eval!(cx, { mod.state.account });
        let id = splash_string(cx, id);
        if bg_jobs::unlock_busy() || self.accounts.iter().all(|a| a.public_key_hex != id) {
            return;
        }
        self.show_identity_status(cx, &i18n::tr("unlocking"));
        bg_jobs::start_chosen_account(self.namespace.clone(), self.password.clone(), id);
    }
}

/// The name and when it was used last: two accounts can have the same name, or none. Without a name
/// the number of contacts helps to tell them apart.
fn row_text(account: &AccountHere) -> String {
    let when = day_and_clock(&ghalbol_core::i18n::current(), 0, account.used_at_ms);
    let used = i18n::trf("account_used", &[("when", &when)]);
    if account.name.is_empty() {
        format!("{}: {}\n{used}", i18n::tr("contacts"), account.contacts)
    } else {
        format!("{}\n{used}", account.name)
    }
}
