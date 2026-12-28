//! Evens out how loud voice notes are. Android gives a recording app the bare microphone, without
//! the gain that calls have, so a note can be too quiet for the loudspeaker. The whole note is
//! known here: it gets one gain, and only the peaks that would then be too high are held down.

use crate::call_media::SAMPLE_RATE_HZ;

/// Loudness of speech after [`raise`], in dB below the loudest a speaker can play.
const TARGET_DB: f32 = -18.0;
/// More would mostly raise the hiss of a room. Calls stop there too.
const MOST_GAIN_DB: f32 = 24.0;
/// Nothing was said in a note that stays below this.
const SILENCE_DB: f32 = -60.0;
/// Pauses, and what is this much quieter than the loud words, do not count as speech.
const PAUSE_DB: f32 = -20.0;
/// No sample gets higher than this, so that nothing crackles.
const CEILING: f32 = 0.89 * i16::MAX as f32;
/// 20 ms.
const FRAME: usize = SAMPLE_RATE_HZ as usize / 50;
/// Peaks are held down in pieces of 5 ms, with a soft way in and out of each.
const PIECE: usize = SAMPLE_RATE_HZ as usize / 200;

fn from_db(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// Mean power of a piece, where 1 is the most there can be.
fn power(pcm: &[i16]) -> f32 {
    let sum: f64 = pcm.iter().map(|&s| (f64::from(s) / 32768.0).powi(2)).sum();
    (sum / pcm.len().max(1) as f64) as f32
}

/// How loud the speech in a note is, or `None` when there is none.
fn speech_db(pcm: &[i16]) -> Option<f32> {
    let mut powers: Vec<f32> = pcm.chunks(FRAME).map(power).collect();
    powers.sort_by(f32::total_cmp);
    // Not the very loudest: that may be a knock on the phone, which counts no more than a loud word.
    let loud = *powers.get(powers.len().checked_sub(1)? * 97 / 100)?;
    let speech = &powers[powers.partition_point(|&p| p < loud * from_db(PAUSE_DB).powi(2))..];
    let db = 10.0 * (speech.iter().map(|p| p.min(loud)).sum::<f32>() / speech.len().max(1) as f32).max(1e-12).log10();
    (db > SILENCE_DB).then_some(db)
}

/// Raise a note that is too quiet. One that is loud enough stays as it is.
pub(crate) fn raise(pcm: &mut [i16]) {
    let Some(db) = speech_db(pcm) else { return };
    let gain_db = (TARGET_DB - db).min(MOST_GAIN_DB);
    // Nobody hears 1 dB, and a note that was raised before is not changed again.
    if gain_db < 1.0 {
        return;
    }
    let gain = from_db(gain_db);
    let highest: Vec<f32> = pcm
        .chunks(PIECE)
        .map(|piece| {
            let peak = piece.iter().map(|s| f32::from(s.unsigned_abs())).fold(0.0, f32::max);
            gain.min(CEILING / peak.max(1.0))
        })
        .collect();
    // The gain at the border of two pieces suits both, so every value between two borders suits
    // the piece they enclose.
    let border = |i: usize| {
        let before = highest[i.saturating_sub(1)];
        before.min(highest[i.min(highest.len() - 1)])
    };
    for (i, piece) in pcm.chunks_mut(PIECE).enumerate() {
        let (from, to) = (border(i), border(i + 1));
        for (k, sample) in piece.iter_mut().enumerate() {
            let gain = from + (to - from) * k as f32 / PIECE as f32;
            *sample = (f32::from(*sample) * gain) as i16;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Words of 300 ms with pauses of 200 ms, `peak` high.
    fn words(peak: f32) -> Vec<i16> {
        (0..SAMPLE_RATE_HZ as usize * 3)
            .map(|i| {
                let t = i as f32 / SAMPLE_RATE_HZ as f32;
                let spoken = if t % 0.5 < 0.3 { 1.0 } else { 0.001 };
                (spoken * peak * (t * 200.0 * std::f32::consts::TAU).sin()) as i16
            })
            .collect()
    }

    fn peak(pcm: &[i16]) -> f32 {
        pcm.iter().map(|s| f32::from(s.unsigned_abs())).fold(0.0, f32::max)
    }

    #[test]
    fn a_quiet_note_becomes_as_loud_as_others() {
        for quiet in [400.0, 1000.0, 2500.0] {
            let mut pcm = words(quiet);
            raise(&mut pcm);
            let db = speech_db(&pcm).unwrap();
            assert!((db - TARGET_DB).abs() < 1.0, "{quiet}: {db}");
            let once = pcm.clone();
            raise(&mut pcm);
            assert_eq!(pcm, once, "raised only once");
        }
    }

    #[test]
    fn loud_notes_and_silence_stay() {
        for mut pcm in [words(12_000.0), vec![3; 48_000], Vec::new(), vec![0; 10]] {
            let before = pcm.clone();
            raise(&mut pcm);
            assert_eq!(pcm, before);
        }
    }

    #[test]
    fn a_whisper_is_not_raised_without_limit() {
        let mut pcm = words(80.0);
        raise(&mut pcm);
        assert!((peak(&pcm) / 80.0 - from_db(MOST_GAIN_DB)).abs() < 0.5, "{}", peak(&pcm));
    }

    #[test]
    fn a_knock_on_the_phone_does_not_crackle_or_keep_the_note_quiet() {
        let mut pcm = words(800.0);
        for (i, s) in pcm[48_000..48_480].iter_mut().enumerate() {
            *s = if i / 24 % 2 == 0 { 30_000 } else { -30_000 };
        }
        raise(&mut pcm);
        assert!(peak(&pcm) <= CEILING, "{}", peak(&pcm));
        assert!(peak(&pcm[96_000..]) > 4000.0, "{}", peak(&pcm[96_000..]));
    }
}
