//! Ringtone and message sound on a computer and an iPhone: which one is chosen, and playing it.
//!
//! The choice belongs to the device, not to an account. A file that the person picked is kept as a
//! copy, so that it still plays when the file itself is gone.

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use crate::call_media::{LinearResampler, SAMPLE_RATE_HZ};
use crate::sounds::{APP, DEVICE, For, NONE, at_first};
use crate::voice_output::Output;

const RING: &[u8] = include_bytes!("../../apps/ghalbol/resources/android/res/raw/ghalbol_ring.ogg");
const MESSAGE: &[u8] = include_bytes!("../../apps/ghalbol/resources/android/res/raw/ghalbol_message.ogg");

const PICKED: &str = "picked:";
const MOST_BYTES: u64 = 30 * 1024 * 1024;
/// Of a song only the start is kept: no call rings longer, and a message is a short thing.
const LONGEST_RING: usize = 60;
const LONGEST_MESSAGE: usize = 15;
/// Of a folder with a whole music collection linked into it.
const MOST_LISTED: usize = 500;

/// Mono at 48 kHz.
pub(crate) type Samples = Arc<Vec<i16>>;

#[derive(Default, Serialize, Deserialize)]
struct Chosen {
    #[serde(default)]
    call: Option<One>,
    #[serde(default)]
    message: Option<One>,
}

#[derive(Clone, Serialize, Deserialize)]
struct One {
    id: String,
    name: String,
}

impl One {
    fn app() -> Self {
        Self { id: APP.into(), name: String::new() }
    }
}

fn folder() -> Option<PathBuf> {
    let cfg = crate::host::cfg(&crate::host::default_app_namespace());
    Some(crate::storage::namespace_data_dir(&cfg).ok()?.join("sounds"))
}

fn read(folder: &Path) -> Chosen {
    let text = fs::read(folder.join("chosen.json")).unwrap_or_default();
    serde_json::from_slice(&text).unwrap_or_default()
}

fn chosen_in(folder: &Path, call: bool) -> One {
    let all = read(folder);
    let what = if call { For::Calls } else { For::Messages };
    if call { all.call } else { all.message }
        .unwrap_or_else(|| One { id: at_first(what).into(), name: String::new() })
}

/// The copy of a picked file.
fn copy(folder: &Path, call: bool) -> PathBuf {
    folder.join(if call { "call.wav" } else { "message.wav" })
}

pub(crate) fn sound_now(call: bool) -> Result<String, String> {
    let one = folder().map_or_else(One::app, |f| chosen_in(&f, call));
    Ok(format!("{}\t{}", one.id, one.name))
}

pub(crate) fn choose_sound(call: bool, id: &str, name: &str) -> Result<bool, String> {
    let chosen = choose_in(&folder().ok_or("no data folder")?, call, id, name)?;
    #[cfg(target_os = "ios")]
    if chosen {
        crate::ios_sounds::chosen(call);
    }
    Ok(chosen)
}

fn choose_in(folder: &Path, call: bool, id: &str, name: &str) -> Result<bool, String> {
    let mut name = name.to_string();
    let mut keep = None;
    if ![APP, DEVICE, NONE].contains(&id) {
        let path = Path::new(id.strip_prefix(PICKED).unwrap_or(id));
        let Some(samples) = decode_file(path, call) else { return Ok(false) };
        if id.starts_with(PICKED) {
            name = stem(path);
        }
        if id.starts_with(PICKED) || !desktop_plays(path) {
            keep = Some(samples);
        }
    }
    fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    if let Some(samples) = &keep {
        fs::write(copy(folder, call), wav(samples)).map_err(|e| e.to_string())?;
    }
    let mut all = read(folder);
    let one = Some(One { id: id.into(), name });
    if call { all.call = one } else { all.message = one }
    let text = serde_json::to_vec(&all).map_err(|e| e.to_string())?;
    fs::write(folder.join("chosen.json"), text).map_err(|e| e.to_string())?;
    if keep.is_none() {
        let _ = fs::remove_file(copy(folder, call));
    }
    Ok(true)
}

fn stem(path: &Path) -> String {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    stem.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ---- The sounds that are on this computer ----

fn places() -> Vec<PathBuf> {
    if cfg!(target_os = "ios") {
        // Apple lets no app at the sounds of the phone.
        return Vec::new();
    }
    let home = directories::BaseDirs::new().map(|d| d.home_dir().to_path_buf()).unwrap_or_default();
    if cfg!(target_os = "windows") {
        let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        vec![PathBuf::from(windows).join("Media")]
    } else if cfg!(target_os = "macos") {
        vec!["/System/Library/Sounds".into(), "/Library/Sounds".into(), home.join("Library/Sounds")]
    } else {
        vec![
            "/usr/share/sounds".into(),
            "/usr/local/share/sounds".into(),
            home.join(".local/share/sounds"),
        ]
    }
}

pub(crate) fn sounds(_call: bool) -> Result<String, String> {
    let mut found = Vec::new();
    for place in places() {
        look(&place, 0, &mut found);
    }
    Ok(found.iter().map(|path| format!("{}\t{}\n", path.display(), shown_name(path))).collect())
}

fn look(folder: &Path, depth: usize, found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(folder) else { return };
    let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        if found.len() >= MOST_LISTED {
            return;
        }
        if path.is_dir() {
            if depth < 3 {
                look(&path, depth + 1, found);
            }
        } else if is_sound(&path) && !is_for_notices(&path) && !path.to_string_lossy().contains(['\t', '\n']) {
            found.push(path);
        }
    }
}

/// Kept by `mac_message_sound`.
fn is_for_notices(path: &Path) -> bool {
    cfg!(target_os = "macos")
        && path.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&crate::host::default_app_namespace()))
}

/// Linux desktops play only these with a notice.
fn desktop_plays(path: &Path) -> bool {
    let ending = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    ["wav", "ogg", "oga"].contains(&ending.as_str())
}

fn is_sound(path: &Path) -> bool {
    let ending = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    ["wav", "ogg", "oga", "mp3", "flac", "aiff", "aif", "m4a", "m4r"].contains(&ending.as_str())
}

/// "phone-incoming-call" as "Phone incoming call", with the set it belongs to: on Linux several
/// sets have sounds of the same name.
fn shown_name(path: &Path) -> String {
    let name = stem(path).replace(['-', '_'], " ");
    let mut letters = name.chars();
    let name: String = letters.next().map(|c| c.to_uppercase().chain(letters).collect()).unwrap_or_default();
    let set = path
        .ancestors()
        .skip(1)
        .filter_map(|p| p.file_name())
        .map(|n| n.to_string_lossy())
        .find(|n| *n != "stereo")
        .filter(|n| cfg!(target_os = "linux") && *n != "sounds");
    match set {
        Some(set) => format!("{name} ({set})"),
        None => name,
    }
}

// ---- Reading a sound ----

fn decode_file(path: &Path, call: bool) -> Option<Samples> {
    if !fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= MOST_BYTES) {
        return None;
    }
    let ending = path.extension().map(|e| e.to_string_lossy().into_owned());
    decode(fs::read(path).ok()?, ending.as_deref(), call)
}

fn decode(bytes: Vec<u8>, ending: Option<&str>, call: bool) -> Option<Samples> {
    // A broken file must not end the app.
    std::panic::catch_unwind(|| try_decode(bytes, ending, call)).ok().flatten()
}

fn try_decode(bytes: Vec<u8>, ending: Option<&str>, call: bool) -> Option<Samples> {
    let most = if call { LONGEST_RING } else { LONGEST_MESSAGE } * SAMPLE_RATE_HZ as usize;
    let mut hint = Hint::new();
    if let Some(ending) = ending {
        hint.with_extension(ending);
    }
    let source = MediaSourceStream::new(Box::new(Cursor::new(bytes)), Default::default());
    let mut format = symphonia::default::get_probe()
        .format(&hint, source, &FormatOptions::default(), &MetadataOptions::default())
        .ok()?
        .format;
    let track = format.tracks().iter().find(|t| t.codec_params.sample_rate.is_some())?;
    let id = track.id;
    let mut decoder =
        symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default()).ok()?;
    let mut to_ours: Option<LinearResampler> = None;
    let mut out: Vec<f32> = Vec::new();
    while let Ok(packet) = format.next_packet() {
        if packet.track_id() != id {
            continue;
        }
        // One damaged part is left out.
        let Ok(part) = decoder.decode(&packet) else { continue };
        let (spec, frames) = (*part.spec(), part.capacity() as u64);
        let channels = spec.channels.count().max(1);
        let mut buffer = SampleBuffer::<f32>::new(frames, spec);
        buffer.copy_interleaved_ref(part);
        let mono: Vec<f32> =
            buffer.samples().chunks(channels).map(|f| f.iter().sum::<f32>() / channels as f32).collect();
        to_ours.get_or_insert_with(|| LinearResampler::new(spec.rate, SAMPLE_RATE_HZ)).process(&mono, &mut out);
        if out.len() >= most {
            out.truncate(most);
            break;
        }
    }
    if out.is_empty() {
        return None;
    }
    Some(Arc::new(out.iter().map(|v| (v.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16).collect()))
}

fn wav(samples: &[i16]) -> Vec<u8> {
    let length = samples.len() as u32 * 2;
    let mut wav = Vec::with_capacity(44 + length as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + length).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&SAMPLE_RATE_HZ.to_le_bytes());
    wav.extend_from_slice(&(SAMPLE_RATE_HZ * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&length.to_le_bytes());
    samples.iter().for_each(|s| wav.extend_from_slice(&s.to_le_bytes()));
    wav
}

/// `None`: silence. A sound that is gone from the computer gives way to GhalBol's.
fn load(folder: Option<&Path>, call: bool, id: &str) -> Option<Samples> {
    let found = match id {
        NONE => return None,
        APP | DEVICE => None,
        _ if id.starts_with(PICKED) => decode_file(&copy(folder?, call), call),
        path => decode_file(Path::new(path), call),
    };
    found.or_else(|| decode(if call { RING } else { MESSAGE }.to_vec(), Some("ogg"), call))
}

/// The chosen ringtone, or `None` for silence.
pub(crate) fn ringtone() -> Option<Samples> {
    let folder = folder();
    let one = folder.as_deref().map_or_else(One::app, |f| chosen_in(f, true));
    load(folder.as_deref(), true, &one.id)
}

/// How a notice of a message sounds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MessageSound {
    Silent,
    /// The desktop's own.
    Desktop,
    Chosen,
}

pub(crate) fn message_sound() -> MessageSound {
    match folder().map_or_else(One::app, |f| chosen_in(&f, false)).id.as_str() {
        NONE => MessageSound::Silent,
        DEVICE => MessageSound::Desktop,
        _ => MessageSound::Chosen,
    }
}

/// The id of the chosen ringtone.
#[cfg(target_os = "ios")]
pub(crate) fn ringtone_id() -> String {
    folder().map_or_else(One::app, |f| chosen_in(&f, true)).id
}

/// The chosen message sound for the file that iOS plays with a notice. `None`: the phone's own.
#[cfg(target_os = "ios")]
pub(crate) fn message_wav() -> Option<Vec<u8>> {
    let folder = folder();
    let one = folder.as_deref().map_or_else(One::app, |f| chosen_in(f, false));
    if one.id == DEVICE {
        return None;
    }
    let silence = || Arc::new(vec![0; SAMPLE_RATE_HZ as usize / 5]);
    Some(wav(&load(folder.as_deref(), false, &one.id).unwrap_or_else(silence)))
}

/// The chosen message sound as a file, for a desktop that plays it with the notice.
#[cfg(target_os = "linux")]
pub(crate) fn message_file() -> Option<PathBuf> {
    let folder = folder()?;
    let one = chosen_in(&folder, false);
    message_file_in(&folder, &one)
}

#[cfg(target_os = "linux")]
fn message_file_in(folder: &Path, one: &One) -> Option<PathBuf> {
    let kept = copy(folder, false);
    if one.id != APP && kept.is_file() {
        return Some(kept);
    }
    if one.id.starts_with(PICKED) {
        return None;
    }
    if one.id != APP && Path::new(&one.id).is_file() {
        return Some(one.id.clone().into());
    }
    let file = folder.join("ghalbol_message.ogg");
    if !fs::metadata(&file).is_ok_and(|m| m.len() == MESSAGE.len() as u64) {
        fs::create_dir_all(folder).ok()?;
        fs::write(&file, MESSAGE).ok()?;
    }
    Some(file)
}

/// The chosen message sound, by the name under which macOS plays it with a notice. macOS looks in
/// this one folder. The app does not play it itself, because macOS does not tell it about Focus.
#[cfg(target_os = "macos")]
pub(crate) fn mac_message_sound() -> Option<String> {
    let folder = folder()?;
    let library = directories::BaseDirs::new()?.home_dir().join("Library/Sounds");
    named_in(&library, &crate::host::default_app_namespace(), load(Some(&folder), false, &chosen_in(&folder, false).id)?)
}

/// Another sound has another name, so that none is played from what macOS remembers.
#[cfg(any(target_os = "macos", test))]
fn named_in(library: &Path, app: &str, samples: Samples) -> Option<String> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    samples.hash(&mut hasher);
    let before = format!("{app}.message-");
    let name = format!("{before}{:016x}.wav", hasher.finish());
    if library.join(&name).is_file() {
        return Some(name);
    }
    fs::create_dir_all(library).ok()?;
    for old in fs::read_dir(library).ok()?.flatten() {
        if old.file_name().to_string_lossy().starts_with(&before) {
            let _ = fs::remove_file(old.path());
        }
    }
    fs::write(library.join(&name), wav(&samples)).ok()?;
    Some(name)
}

// ---- Playing ----

/// Plays to the end, or until `stop`.
pub(crate) fn play_through(samples: &Samples, stop: &AtomicBool) {
    let at = Arc::new(AtomicUsize::new(0));
    let (sound, next) = (Arc::clone(samples), Arc::clone(&at));
    let output = Output::start(None, move || {
        sound.get(next.fetch_add(1, Ordering::Relaxed)).copied().unwrap_or(0)
    });
    let output = match output {
        Ok(output) => output,
        Err(e) => return crate::flow_log::warn("sounds", format!("not played: {e}")),
    };
    // What the speaker has not played yet when the last sample was taken.
    let end = samples.len() + SAMPLE_RATE_HZ as usize / 4;
    let mut waited = Duration::ZERO;
    let most = Duration::from_secs(samples.len() as u64 / u64::from(SAMPLE_RATE_HZ) + 2);
    while at.load(Ordering::Relaxed) < end && !stop.load(Ordering::Relaxed) && !output.gone() && waited < most {
        std::thread::sleep(Duration::from_millis(20));
        waited += Duration::from_millis(20);
    }
}

static TRIED: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);

fn start(load: impl FnOnce() -> Option<Samples> + Send + 'static) {
    let _ = stop_sound();
    let stop = Arc::new(AtomicBool::new(false));
    *TRIED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::clone(&stop));
    if cfg!(test) {
        return;
    }
    std::thread::spawn(move || {
        if let Some(samples) = load() {
            play_through(&samples, &stop);
        }
    });
}

pub(crate) fn play_sound(call: bool, id: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    if id == DEVICE {
        return stop_sound().map(|()| crate::windows_notice::play_usual());
    }
    // macOS plays the usual sound of a notice only with one. This is its sound for the rest.
    #[cfg(target_os = "macos")]
    if id == DEVICE {
        return stop_sound().map(|()| objc2_app_kit::NSBeep());
    }
    #[cfg(target_os = "linux")]
    let id = if id == DEVICE { usual().unwrap_or_else(|| id.into()) } else { id.to_string() };
    #[cfg(not(target_os = "linux"))]
    let id = id.to_string();
    if !crate::sounds::can_be_heard(&id) {
        return stop_sound();
    }
    start(move || load(folder().as_deref(), call, &id));
    Ok(())
}

/// The file behind the name that a notice gives (`linux_notice`), in the set that every other one
/// builds on.
#[cfg(target_os = "linux")]
fn usual() -> Option<String> {
    ["/usr/share/sounds/freedesktop/stereo/message-new-instant.oga"]
        .into_iter()
        .find(|p| Path::new(p).is_file())
        .map(Into::into)
}

/// The desktop shows the notice but plays nothing.
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub(crate) fn play_message() {
    start(|| {
        let folder = folder();
        let one = folder.as_deref().map_or_else(One::app, |f| chosen_in(f, false));
        load(folder.as_deref(), false, &one.id)
    });
}

pub(crate) fn stop_sound() -> Result<(), String> {
    if let Some(stop) = TRIED.lock().unwrap_or_else(|e| e.into_inner()).take() {
        stop.store(true, Ordering::Relaxed);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loudest(samples: &Samples) -> i16 {
        samples.iter().map(|s| s.saturating_abs()).max().unwrap_or(0)
    }

    #[test]
    fn our_own_sounds_can_be_played() {
        for (call, seconds) in [(true, 3..8), (false, 1..3)] {
            let sound = load(None, call, APP).unwrap();
            assert!(seconds.contains(&(sound.len() / SAMPLE_RATE_HZ as usize)));
            assert!(loudest(&sound) > 20_000);
        }
        assert!(load(None, true, NONE).is_none());
    }

    #[test]
    fn a_picked_file_plays_also_when_it_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        let (folder, file) = (dir.path().join("sounds"), dir.path().join("My  song.wav"));
        fs::write(&file, wav(&vec![1234; 48_000])).unwrap();
        let picked = format!("{PICKED}{}", file.display());
        assert_eq!(choose_in(&folder, true, &picked, ""), Ok(true));
        fs::remove_file(&file).unwrap();
        let one = chosen_in(&folder, true);
        assert_eq!(one.name, "My song");
        assert!(loudest(&load(Some(&folder), true, &one.id).unwrap()).abs_diff(1234) < 5);
        assert_eq!(chosen_in(&folder, false).id, APP);

        assert_eq!(choose_in(&folder, true, NONE, ""), Ok(true));
        assert!(!copy(&folder, true).exists());
    }

    /// The desktop gets a file that it can play, also for a sound of another kind on the computer.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_notice_gets_a_kind_that_desktops_play() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("sounds");
        for (name, own_copy) in [("bell.flac", true), ("bell.wav", false)] {
            // The reader goes by the content.
            let file = dir.path().join(name);
            fs::write(&file, wav(&[1234; 4_800])).unwrap();
            let id = file.display().to_string();
            assert_eq!(choose_in(&folder, false, &id, "Bell"), Ok(true));
            let given = message_file_in(&folder, &chosen_in(&folder, false)).unwrap();
            assert_eq!(given, if own_copy { copy(&folder, false) } else { file });
        }
    }

    #[test]
    fn a_mac_keeps_one_file_for_its_notices() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Bell.wav"), b"not ours").unwrap();
        let named = |v: i16| named_in(dir.path(), "app", Arc::new(vec![v; 480])).unwrap();
        let first = named(1);
        assert_eq!(first, named(1));
        let second = named(2);
        assert_ne!(first, second);
        assert!(!dir.path().join(&first).exists() && dir.path().join(&second).exists());
        assert!(dir.path().join("Bell.wav").exists());
    }

    #[test]
    fn what_is_no_sound_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("letter.mp3");
        fs::write(&file, b"Dear Asha").unwrap();
        for id in [format!("{PICKED}{}", file.display()), file.display().to_string(), "/not/there.wav".into()] {
            assert_eq!(choose_in(dir.path(), false, &id, "x"), Ok(false));
        }
        assert_eq!(chosen_in(dir.path(), false).id, APP);
    }

    #[test]
    fn a_sound_that_is_gone_gives_way_to_ours() {
        assert_eq!(load(None, false, "/not/there.oga").unwrap().len(), load(None, false, APP).unwrap().len());
    }

    #[test]
    fn a_long_song_is_cut() {
        let long = wav(&vec![1; 48_000 * 20]);
        assert_eq!(decode(long, Some("wav"), false).unwrap().len(), 48_000 * LONGEST_MESSAGE);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn sounds_have_readable_names() {
        let name = |path: &str| shown_name(Path::new(path));
        assert_eq!(name("/usr/share/sounds/freedesktop/stereo/phone-incoming-call.oga"), "Phone incoming call (freedesktop)");
        assert_eq!(name("/usr/share/sounds/bell.wav"), "Bell");
    }
}
