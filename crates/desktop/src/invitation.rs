//! The text that someone sends to be connected to, and what the other side reads from it.

use crate::ui::spaced_number;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Invitation {
    pub number: i64,
    /// The eight digits of the random password.
    pub password: String,
}

impl Invitation {
    /// What is sent to the other side. The link carries everything behind the `#`, which a browser
    /// keeps to itself.
    pub(crate) fn text(&self, server: &str) -> String {
        let Self { number, password } = self;
        t!(
            "home.invitation",
            number = spaced_number(*number),
            password = spaced_password(password),
            link = format!("{}/#{number}.{password}", server.trim_end_matches('/'))
        )
        .into()
    }

    /// Finds the link in whatever was pasted, and the server that it leads to.
    pub(crate) fn find(text: &str) -> Option<(Self, &str)> {
        text.match_indices('#').find_map(|(at, _)| {
            let (number, rest) = text[at + 1..].split_once('.')?;
            let password = rest.get(..8)?;
            let more = rest[8..].starts_with(|c: char| c.is_ascii_digit());
            let digits = |text: &str| text.bytes().all(|b| b.is_ascii_digit());
            if more || number.len() > 18 || !digits(number) || !digits(password) {
                return None;
            }
            let address = text[..at].trim_end_matches('/');
            let schemes = ["http://", "https://"].map(|scheme| address.rfind(scheme));
            let start = schemes.into_iter().flatten().max();
            let server = start.map_or("", |start| &address[start..]);
            let invitation = Self {
                number: number.parse().ok()?,
                password: password.to_owned(),
            };
            Some((invitation, server))
        })
    }
}

/// The eight digits in two groups that are easy to read out.
pub(crate) fn spaced_password(password: &str) -> String {
    let (first, second) = password.split_at(4);
    format!("{first} {second}")
}

#[cfg(test)]
mod tests {
    use super::Invitation;

    #[test]
    fn the_other_side_reads_what_was_sent() {
        let sent = Invitation {
            number: 384_272_776,
            password: "02946855".into(),
        };
        let text = sent.text("https://desk.example.com/");
        assert!(text.contains("384 272 776") && text.contains("0294 6855"));
        // An input line drops the line breaks.
        for pasted in [text.clone(), text.replace('\n', "")] {
            let found = Invitation::find(&pasted);
            assert_eq!(found, Some((sent.clone(), "https://desk.example.com")));
        }
        let link = "http://192.0.2.7:9120/#384272776.02946855";
        assert_eq!(Invitation::find(link).unwrap().1, "http://192.0.2.7:9120");
        let link = "http:// https://http-desk.example/#384272776.02946855";
        assert_eq!(
            Invitation::find(link).unwrap().1,
            "https://http-desk.example"
        );
    }

    #[test]
    fn other_texts_are_no_invitation() {
        for text in [
            "",
            "384 272 776",
            "渲染 #3",
            "#384272776",
            "#384272776.1234567",
            "#384272776.123456789",
            "#12a.12345678",
            "#1.1234567好",
            "#9999999999999999999.12345678",
        ] {
            assert_eq!(Invitation::find(text), None, "{text}");
        }
    }
}
