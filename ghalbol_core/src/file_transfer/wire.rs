//! What the two devices say to each other about one file.
//!
//! `MARK ‖ kind ‖ key16 ‖ body`. The way they travel on is already encrypted and has checked who is
//! on the other end. Numbers are big endian.

use sha2::{Digest, Sha256};

/// First byte. Versions before this one expect JSON here and ignore the message.
pub(super) const MARK: u8 = 0xF1;
const HEAD: usize = 2 + 16;
/// What a message adds to the piece it carries.
pub(crate) const PIECE_HEAD: usize = HEAD + 8;

/// Names a transfer. Both devices derive it from the id of the message that offers the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Key([u8; 16]);

impl Key {
    /// For what is not about one file.
    pub(crate) const NONE: Self = Self([0; 16]);

    pub(crate) fn of(message_id: &str) -> Self {
        let mut hash = Sha256::new();
        hash.update(b"ghalbol file transfer v1");
        hash.update(message_id.as_bytes());
        let mut key = [0u8; 16];
        key.copy_from_slice(&hash.finalize()[..16]);
        Self(key)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Say {
    /// Receiver: send the pieces from this one on.
    Want { from: u64 },
    /// Sender: one piece.
    Piece { index: u64, bytes: Vec<u8> },
    /// Receiver: every piece before this one is safely here.
    Got { before: u64 },
    /// Receiver: the whole file is here and is the one that was offered.
    Done,
    /// Either side: not now. The other one asks or offers again later.
    Pause,
    /// Either side: never again. The file was cancelled, deleted or is not the offered one.
    Gone,
    /// Sender: the file can be asked for, for example after a pause.
    Ready,
    /// Either side: its addresses for a direct path, as JSON.
    Path(Vec<u8>),
    /// Sender: a small file whose message is in the mailbox too. `head` is that message, sealed as
    /// for the mailbox, without the `size` bytes of the file.
    Small { size: u64, head: Vec<u8> },
    /// Not about files: [`super::live`] uses the same ways.
    Live(Vec<u8>),
}

impl Say {
    pub(crate) fn pack(&self, key: Key) -> Vec<u8> {
        let (kind, number, bytes): (u8, Option<u64>, &[u8]) = match self {
            Say::Want { from } => (1, Some(*from), &[]),
            Say::Piece { index, bytes } => (2, Some(*index), bytes),
            Say::Got { before } => (3, Some(*before), &[]),
            Say::Done => (4, None, &[]),
            Say::Pause => (5, None, &[]),
            Say::Gone => (6, None, &[]),
            Say::Ready => (7, None, &[]),
            Say::Path(offer) => (8, None, offer),
            Say::Small { size, head } => (9, Some(*size), head),
            Say::Live(said) => (10, None, said),
        };
        let mut out = Vec::with_capacity(PIECE_HEAD + bytes.len());
        out.extend([MARK, kind]);
        out.extend(key.0);
        if let Some(number) = number {
            out.extend(number.to_be_bytes());
        }
        out.extend(bytes);
        out
    }

    /// `None`: not one of these messages, or one from a later version.
    pub(crate) fn unpack(message: &[u8]) -> Option<(Key, Self)> {
        let (head, body) = message.split_at_checked(HEAD)?;
        if head[0] != MARK {
            return None;
        }
        let key = Key(head[2..].try_into().ok()?);
        let number = || body.first_chunk::<8>().map(|n| u64::from_be_bytes(*n));
        let say = match head[1] {
            1 => Say::Want { from: number()? },
            2 => Say::Piece { index: number()?, bytes: body[8..].to_vec() },
            3 => Say::Got { before: number()? },
            4 => Say::Done,
            5 => Say::Pause,
            6 => Say::Gone,
            7 => Say::Ready,
            8 => Say::Path(body.to_vec()),
            9 => Say::Small { size: number()?, head: body[8..].to_vec() },
            10 => Say::Live(body.to_vec()),
            _ => return None,
        };
        Some((key, say))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_said_is_understood_and_nothing_else() {
        let key = Key::of("m1");
        for say in [
            Say::Want { from: 7 },
            Say::Piece { index: u64::MAX, bytes: b"abc".to_vec() },
            Say::Got { before: 9 },
            Say::Done,
            Say::Pause,
            Say::Gone,
            Say::Ready,
            Say::Path(b"{}".to_vec()),
            Say::Small { size: 5, head: b"{}".to_vec() },
            Say::Live(b"x".to_vec()),
        ] {
            assert_eq!(Say::unpack(&say.pack(key)), Some((key, say)));
        }
        assert_ne!(key, Key::of("m2"));
        assert_eq!(Say::unpack(br#"{"action":"fetch","blob_id":"0123456789"}"#), None);
        assert_eq!(Say::unpack(&Say::Got { before: 1 }.pack(key)[..HEAD + 7]), None);
        assert_eq!(Say::unpack(&[]), None);
    }
}
