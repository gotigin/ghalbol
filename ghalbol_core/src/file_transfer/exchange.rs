//! One file over one way between the devices: [`send`] on one side, [`receive`] on the other.

use std::sync::Arc;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use tokio::sync::mpsc;

use super::pace::{Limits, Pace};
use super::wire::{Key, Say};
use crate::local_media::Source;
use crate::piece_file::{PieceFile, piece_count, piece_len};

/// Without a piece for this long the receiver asks again.
const ASK_AGAIN: Duration = Duration::from_secs(10);
/// The same after a piece that does not follow the last one.
const ASK_AFTER_GAP: Duration = Duration::from_secs(1);
/// Without a word from the other side for this long the way counts as gone.
const SILENT: Duration = Duration::from_secs(45);
/// How often the sender looks whether it may go on.
const LOOK: Duration = Duration::from_millis(200);

/// An ordered way to the other device, for the messages of one transfer.
pub(crate) struct Way {
    pub(crate) out: mpsc::Sender<Vec<u8>>,
    pub(crate) incoming: mpsc::Receiver<Say>,
}

/// Why an exchange ended without the whole file being there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Stopped {
    /// The way broke. What has arrived is kept.
    Lost,
    /// The other side does not want to go on now.
    Paused,
    /// The other side has given the file up.
    Gone,
    /// This device could not read or write its own file.
    Storage(String),
    /// What arrived is not the file that was offered.
    WrongFile,
}

impl Way {
    async fn say(&self, key: Key, say: Say) -> Result<(), Stopped> {
        self.out.send(say.pack(key)).await.map_err(|_| Stopped::Lost)
    }
}

/// Send `source` as the other side asks for it, until it has everything. `limits` is asked again
/// and again: `None` holds the file back for now, for example during a call through the server.
/// `progress` gets the bytes that have safely arrived.
pub(crate) async fn send(
    way: &mut Way,
    key: Key,
    source: Arc<Source>,
    limits: impl Fn() -> Option<Limits>,
    progress: impl Fn(u64),
) -> Result<(), Stopped> {
    let len = source.len();
    let pieces = piece_count(len);
    let mut pace = Pace::new();
    // Nothing is sent before the other side has asked.
    let mut next = None;
    let mut heard = Instant::now();
    let mut look = tokio::time::interval(LOOK);
    look.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        if let (Some(index), Some(limits)) = (next.filter(|n| *n < pieces), limits()) {
            if pace.may_send(limits) {
                let from = Arc::clone(&source);
                let bytes = tokio::task::spawn_blocking(move || from.read_piece(index))
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|read| read)
                    .map_err(Stopped::Storage)?;
                pace.sent(index, Instant::now());
                way.say(key, Say::Piece { index, bytes }).await?;
                next = Some(index + 1);
                // A word from the other side comes before the next piece.
                if way.incoming.is_empty() {
                    continue;
                }
            }
        } else if limits().is_none() {
            // Held back by this side: the other one has nothing to answer.
            heard = Instant::now();
        }
        tokio::select! {
            said = way.incoming.recv() => {
                heard = Instant::now();
                match said.ok_or(Stopped::Lost)? {
                    Say::Want { from } => {
                        pace.restart();
                        next = Some(from.min(pieces));
                        progress(bytes_before(len, from));
                    }
                    Say::Got { before } => {
                        let now = limits().unwrap_or(Limits { most: 1, in_call: true });
                        pace.got(before, Instant::now(), now);
                        progress(bytes_before(len, before));
                    }
                    Say::Done => {
                        progress(len);
                        return Ok(());
                    }
                    Say::Pause => return Err(Stopped::Paused),
                    Say::Gone => return Err(Stopped::Gone),
                    Say::Piece { .. } | Say::Ready | Say::Path(_) | Say::Small { .. } | Say::Live(_) => {}
                }
            }
            _ = look.tick() => {
                if heard.elapsed() > SILENT {
                    return Err(Stopped::Lost);
                }
            }
        }
    }
}

/// Get the missing pieces of `file` and check that the whole is the file that was offered.
/// `may_wait` tells that the sender is known to hold the file back, so silence means nothing.
pub(crate) async fn receive(
    way: &mut Way,
    key: Key,
    file: Arc<PieceFile>,
    sha256_hex: &str,
    may_wait: impl Fn() -> bool,
    progress: impl Fn(u64),
) -> Result<(), Stopped> {
    let len = file.len();
    let pieces = piece_count(len);
    let there = Arc::clone(&file);
    let (mut next, mut hash) = tokio::task::spawn_blocking(move || already_here(&there))
        .await
        .map_err(|e| Stopped::Storage(e.to_string()))?;
    progress(bytes_before(len, next));
    let mut heard = Instant::now();
    let mut asked = Instant::now();
    if next < pieces {
        way.say(key, Say::Want { from: next }).await?;
    }
    while next < pieces {
        let said = match tokio::time::timeout(LOOK, way.incoming.recv()).await {
            Ok(said) => said.ok_or(Stopped::Lost)?,
            Err(_) => {
                if may_wait() {
                    heard = Instant::now();
                } else if heard.elapsed() > SILENT {
                    return Err(Stopped::Lost);
                }
                if heard.max(asked).elapsed() > ASK_AGAIN {
                    asked = Instant::now();
                    way.say(key, Say::Want { from: next }).await?;
                }
                continue;
            }
        };
        heard = Instant::now();
        match said {
            Say::Piece { index, bytes } if index == next => {
                if bytes.len() != piece_len(len, index) {
                    return Err(Stopped::WrongFile);
                }
                hash.update(&bytes);
                let to = Arc::clone(&file);
                tokio::task::spawn_blocking(move || to.write_piece(index, &bytes))
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|written| written.map_err(|e| e.to_string()))
                    .map_err(Stopped::Storage)?;
                next += 1;
                progress(bytes_before(len, next));
                way.say(key, Say::Got { before: next }).await?;
            }
            // The way has changed and pieces were lost with the old one. Those that follow are
            // of no use, so one question is enough for all of them.
            Say::Piece { index, .. } if index > next => {
                if asked.elapsed() > ASK_AFTER_GAP {
                    asked = Instant::now();
                    way.say(key, Say::Want { from: next }).await?;
                }
            }
            // One that was under way when we asked again.
            Say::Piece { .. } | Say::Want { .. } | Say::Got { .. } | Say::Done | Say::Ready | Say::Path(_)
            | Say::Small { .. } | Say::Live(_) => {}
            Say::Pause => return Err(Stopped::Paused),
            Say::Gone => return Err(Stopped::Gone),
        }
    }
    if !hex::encode(hash.finalize()).eq_ignore_ascii_case(sha256_hex.trim()) {
        way.say(key, Say::Gone).await?;
        return Err(Stopped::WrongFile);
    }
    let whole = Arc::clone(&file);
    tokio::task::spawn_blocking(move || whole.sync())
        .await
        .map_err(|e| e.to_string())
        .and_then(|synced| synced.map_err(|e| e.to_string()))
        .map_err(Stopped::Storage)?;
    // The file is complete, whether or not the other side still hears it.
    let _ = way.say(key, Say::Done).await;
    Ok(())
}

/// The first piece that is missing, and the hash of everything before it.
fn already_here(file: &PieceFile) -> (u64, Sha256) {
    let mut hash = Sha256::new();
    let pieces = piece_count(file.len());
    for index in 0..pieces {
        match file.read_piece(index) {
            Ok(bytes) => hash.update(&bytes),
            Err(_) => return (index, hash),
        }
    }
    (pieces, hash)
}

fn bytes_before(len: u64, piece: u64) -> u64 {
    piece.saturating_mul(crate::piece_file::PIECE_BYTES as u64).min(len)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    use zeroize::Zeroizing;

    const LEN: usize = 40 * crate::piece_file::PIECE_BYTES + 77;
    const LIMITS: Limits = Limits { most: 24, in_call: false };

    fn content() -> Vec<u8> {
        (0..LEN).map(|i| (i / 7 % 251) as u8).collect()
    }

    fn sha(bytes: &[u8]) -> String {
        hex::encode(Sha256::digest(bytes))
    }

    fn part(dir: &std::path::Path, new: bool) -> Arc<PieceFile> {
        let key = crate::local_store::current_key().unwrap();
        let start = if new { PieceFile::create } else { PieceFile::resume };
        Arc::new(start(&dir.join("f.part"), &key, "t", LEN as u64).unwrap())
    }

    /// Two ends of a way that takes 5 ms and breaks after `carries` messages from the sender.
    fn ways(carries: usize) -> (Way, Way) {
        let line = |carries: usize| {
            let (out, mut from) = mpsc::channel::<Vec<u8>>(1);
            let (to, incoming) = mpsc::channel(64);
            tokio::spawn(async move {
                for _ in 0..carries {
                    let Some(message) = from.recv().await else { return };
                    tokio::time::sleep(Duration::from_millis(5)).await;
                    let (_, say) = Say::unpack(&message).unwrap();
                    if to.send(say).await.is_err() {
                        return;
                    }
                }
            });
            (out, incoming)
        };
        let (to_receiver, at_receiver) = line(carries);
        let (to_sender, at_sender) = line(usize::MAX);
        (Way { out: to_receiver, incoming: at_sender }, Way { out: to_sender, incoming: at_receiver })
    }

    fn source(bytes: Vec<u8>) -> Arc<Source> {
        Arc::new(Source::Whole(Zeroizing::new(bytes)))
    }

    #[tokio::test(start_paused = true)]
    async fn a_broken_transfer_continues_where_it_stopped() {
        let td = tempfile::TempDir::new().unwrap();
        let (key, sha) = (Key::of("m"), sha(&content()));
        let sent = AtomicU64::new(0);
        let (mut a, mut b) = ways(15);
        let (_, got) = tokio::join!(
            async {
                let _ = send(&mut a, key, source(content()), || Some(LIMITS), |_| {}).await;
            },
            async {
                let got = receive(&mut b, key, part(td.path(), true), &sha, || false, |_| {}).await;
                drop(b);
                got
            }
        );
        assert_eq!(got, Err(Stopped::Lost));

        let (mut a, mut b) = ways(usize::MAX);
        let first = AtomicU64::new(u64::MAX);
        let file = part(td.path(), false);
        let (sent_all, got) = tokio::join!(
            send(&mut a, key, source(content()), || Some(LIMITS), |n| sent.store(n, Ordering::Relaxed)),
            receive(&mut b, key, Arc::clone(&file), &sha, || false, |n| {
                first.fetch_min(n, Ordering::Relaxed);
            })
        );
        assert_eq!((sent_all, got), (Ok(()), Ok(())));
        assert_eq!(first.into_inner(), 15 * crate::piece_file::PIECE_BYTES as u64);
        assert_eq!(sent.into_inner(), LEN as u64);
        let back: Vec<u8> = (0..41).flat_map(|i| file.read_piece(i).unwrap()).collect();
        assert!(back == content());
    }

    #[tokio::test(start_paused = true)]
    async fn another_file_than_the_offered_one_is_refused() {
        let td = tempfile::TempDir::new().unwrap();
        let (mut a, mut b) = ways(usize::MAX);
        let mut other = content();
        other[LEN / 2] ^= 1;
        let sha = sha(&content());
        let (sent, got) = tokio::join!(
            send(&mut a, Key::of("m"), source(other), || Some(LIMITS), |_| {}),
            receive(&mut b, Key::of("m"), part(td.path(), true), &sha, || false, |_| {})
        );
        assert_eq!((sent, got), (Err(Stopped::Gone), Err(Stopped::WrongFile)));
    }

    #[tokio::test(start_paused = true)]
    async fn a_file_held_back_for_a_long_call_goes_on_after_it() {
        let td = tempfile::TempDir::new().unwrap();
        let (mut a, mut b) = ways(usize::MAX);
        let (in_call, sha) = (AtomicBool::new(true), sha(&content()));
        let calling = || in_call.load(Ordering::Relaxed);
        let (_, sent, got) = tokio::join!(
            async {
                tokio::time::sleep(Duration::from_secs(600)).await;
                in_call.store(false, Ordering::Relaxed);
            },
            send(&mut a, Key::of("m"), source(content()), || (!calling()).then_some(LIMITS), |_| {}),
            receive(&mut b, Key::of("m"), part(td.path(), true), &sha, calling, |_| {})
        );
        assert_eq!((sent, got), (Ok(()), Ok(())));
    }

    #[tokio::test(start_paused = true)]
    async fn a_silent_way_is_given_up() {
        let td = tempfile::TempDir::new().unwrap();
        let (out, _kept) = mpsc::channel(64);
        let (_says_nothing, incoming) = mpsc::channel(1);
        let mut b = Way { out, incoming };
        let got = receive(&mut b, Key::of("m"), part(td.path(), true), "", || false, |_| {}).await;
        assert_eq!(got, Err(Stopped::Lost));
    }
}
