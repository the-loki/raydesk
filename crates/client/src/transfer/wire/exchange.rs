//! What one side knows about both clipboards, and what follows from it.
use crate::transfer::clipboard::Mark;
use std::time::{Duration, Instant};

/// The same contents within this time after an exchange are no new copy. Clipboard managers, for
/// example, take over whatever arrives.
pub(super) const SETTLED: Duration = Duration::from_secs(1);

/// What to do with the contents of the clipboard here.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Answer {
    Send,
    AlreadyThere,
    Nothing,
}

#[derive(Default)]
pub(super) struct Exchange {
    /// What both clipboards had after the last exchange.
    same: Option<Mark>,
    /// When that was.
    at: Option<Instant>,
    /// What the clipboard here had when contents set out that nobody asked for.
    before: Option<Mark>,
    /// What the clipboard here had at the last look.
    here: Option<Mark>,
    /// Whether the other side has something newer that is not here.
    is_behind: bool,
    /// What came here at last.
    brought: Option<Mark>,
}

impl Exchange {
    /// Both sides start with what is here.
    pub fn starts(&mut self, here: Option<Mark>) {
        self.same = here;
    }

    /// Someone looked at what the clipboard here has.
    pub fn looked(&mut self, here: Option<Mark>) {
        self.here = here;
    }

    /// Even if it stays there, it is newer than what was here at the last look.
    pub fn copied_there(&mut self) {
        self.same = self.here;
        self.is_behind = true;
    }

    pub fn emptied_there(&mut self) {
        self.same = None;
    }

    /// What is here now is newer than what is there, even if it is the same again.
    pub fn copied_here(&mut self, now: Instant) {
        if self.is_behind && self.is_settled(now) {
            self.same = None;
            self.brought = None;
        }
    }

    /// Whether the other side has to hear of what the clipboard here has now.
    pub fn is_news(&mut self, here: Option<Mark>, now: Instant) -> bool {
        if here.is_some() && here == self.same && !self.is_settled(now) {
            return false;
        }
        (self.same, self.at) = (here, Some(now));
        true
    }

    /// Whether something else may be copied here, and not an echo of the last exchange.
    fn is_settled(&self, now: Instant) -> bool {
        self.at.is_none_or(|at| now - at >= SETTLED)
    }

    /// Contents that nobody asked for set out, and may replace what is here.
    pub fn sets_out(&mut self, here: Option<Mark>) {
        self.before = here;
    }

    /// They set out on the other side. A change that it does not know of yet is newer too.
    pub fn sets_out_there(&mut self) {
        self.before = self.same;
    }

    /// Whether what is here now was copied after they set out, and stays.
    pub fn is_newer(&self, here: Mark) -> bool {
        self.before
            .is_none_or(|before| before.copied != here.copied)
    }

    /// Both clipboards have what came here.
    pub fn arrived(&mut self, mark: Mark, now: Instant) {
        self.same = Some(mark);
        self.at = Some(now);
        (self.here, self.brought) = (self.same, self.same);
        self.is_behind = false;
    }

    /// Both clipboards have what went there.
    pub fn sent(&mut self, here: Option<Mark>) {
        self.same = here;
        self.is_behind = false;
        self.brought = None;
    }

    /// For contents that someone wants to have there. The other side is `watched` if it tells
    /// about its clipboard.
    pub fn answer(&mut self, here: Option<Mark>, watched: bool) -> Answer {
        self.here = here;
        if watched && (here.is_none() || here == self.same) {
            Answer::AlreadyThere
        } else {
            Answer::Send
        }
    }

    /// For contents that would go there without being asked for, if they can.
    pub fn answer_unasked(&mut self, here: Option<Mark>, watched: bool, can_go: bool) -> Answer {
        // What came from there may have been cleared there on purpose.
        let returns = here == self.brought;
        match self.answer(here, watched) {
            Answer::Send if watched && can_go && !returns => Answer::Send,
            _ => Answer::Nothing,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transfer::{Contents, Kind};
    use Answer::*;

    fn text(text: &str) -> Mark {
        Contents::Memory(Kind::Text, text.into()).mark()
    }

    const MOMENT: Duration = Duration::from_millis(300);

    #[test]
    fn contents_go_there_once_until_something_else_is_copied_there() {
        let (mut both, a) = (Exchange::default(), Some(text("a")));
        assert_eq!(both.answer_unasked(a, true, true), Send);
        both.sent(a);
        assert_eq!(both.answer_unasked(a, true, true), Nothing);
        assert_eq!(both.answer(a, true), AlreadyThere);
        both.looked(Some(text("b")));
        both.copied_there();
        assert_eq!(both.answer(a, true), Send);

        // An empty clipboard has nothing to bring.
        assert_eq!(both.answer(None, true), AlreadyThere);
    }

    #[test]
    fn contents_go_nowhere_unasked_if_they_cannot_or_the_host_does_not_tell_of_its_own() {
        let (mut both, a) = (Exchange::default(), Some(text("a")));
        assert_eq!(both.answer_unasked(a, true, false), Nothing);
        assert_eq!(both.answer_unasked(a, false, true), Nothing);
        both.sent(a);
        // Nobody knows whether they are still there.
        assert_eq!(both.answer(a, false), Send);
    }

    #[test]
    fn what_was_copied_there_is_newer_than_what_was_here_until_someone_copies_here() {
        let start = Instant::now();
        let (mut both, a) = (Exchange::default(), Some(text("a")));
        both.looked(a);
        both.copied_there();
        assert_eq!(both.answer_unasked(a, true, true), Nothing);
        both.copied_here(start);
        assert_eq!(both.answer_unasked(a, true, true), Send);
    }

    #[test]
    fn what_came_from_there_does_not_return_after_it_was_cleared_there() {
        let start = Instant::now();
        let (mut both, a) = (Exchange::default(), text("a"));
        both.copied_there();
        both.arrived(a, start);
        both.emptied_there();
        assert_eq!(both.answer_unasked(Some(a), true, true), Nothing);
        // A paste wants it there all the same.
        assert_eq!(both.answer(Some(a), true), Send);
        assert_eq!(both.answer_unasked(Some(text("b")), true, true), Send);
    }

    #[test]
    fn an_echo_of_the_last_exchange_is_no_copy_and_the_same_contents_later_are_one() {
        let start = Instant::now();
        let (mut both, a) = (Exchange::default(), text("a"));
        both.arrived(a, start);
        assert!(!both.is_news(Some(a), start + MOMENT));
        assert!(both.is_news(Some(text("b")), start + MOMENT));
        assert!(!both.is_news(Some(text("b")), start + 2 * MOMENT));
        assert!(both.is_news(Some(text("b")), start + MOMENT + SETTLED));
        assert!(both.is_news(None, start + MOMENT + SETTLED));
        assert!(both.is_news(None, start + MOMENT + SETTLED));

        both.arrived(a, start);
        both.looked(Some(a));
        both.copied_there();
        both.copied_here(start + MOMENT);
        assert_eq!(both.answer(Some(a), true), AlreadyThere);
        both.copied_here(start + SETTLED);
        assert_eq!(both.answer(Some(a), true), Send);
    }

    #[test]
    fn contents_that_nobody_asked_for_replace_only_what_was_here_when_they_set_out() {
        let (mut both, a, b) = (Exchange::default(), text("a"), text("b"));
        both.sets_out(Some(a));
        assert!(!both.is_newer(a));
        assert!(both.is_newer(b));
        both.sets_out(None);
        assert!(both.is_newer(a));

        both.starts(Some(a));
        both.sets_out_there();
        assert!(!both.is_newer(a));
        assert!(both.is_newer(b));
    }
}
