package dev.makepad.android;

import android.content.Context;
import android.os.Bundle;
import android.speech.tts.TextToSpeech;
import android.speech.tts.UtteranceProgressListener;
import android.speech.tts.Voice;

import java.io.File;
import java.nio.file.Files;
import java.util.Locale;
import java.util.Set;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;

/**
 * The phone's own voice for the spoken steps of a call ({@code call_voice.rs}). It only makes the
 * sound; the call plays it, so that it comes out where the call does.
 */
public final class GhalbolSpeech {
    private static final long WAIT_S = 10;

    /**
     * Called from Rust on a thread of its own. The sentence as a WAV file, or null if the phone has
     * no voice for the language that works without the internet.
     */
    static byte[] speak(Context context, String text, String language) {
        CountDownLatch ready = new CountDownLatch(1);
        int[] started = {TextToSpeech.ERROR};
        TextToSpeech speech =
                new TextToSpeech(
                        context.getApplicationContext(),
                        status -> {
                            started[0] = status;
                            ready.countDown();
                        });
        File file = null;
        try {
            if (!ready.await(WAIT_S, TimeUnit.SECONDS) || started[0] != TextToSpeech.SUCCESS) {
                return null;
            }
            Voice voice = voiceFor(speech, Locale.forLanguageTag(language));
            if (voice == null || speech.setVoice(voice) != TextToSpeech.SUCCESS) {
                return null;
            }
            CountDownLatch done = new CountDownLatch(1);
            boolean[] spoken = {false};
            speech.setOnUtteranceProgressListener(
                    new UtteranceProgressListener() {
                        @Override
                        public void onStart(String id) {}

                        @Override
                        public void onDone(String id) {
                            spoken[0] = true;
                            done.countDown();
                        }

                        @Override
                        public void onError(String id) {
                            done.countDown();
                        }
                    });
            file = File.createTempFile("step", ".wav", context.getCacheDir());
            if (speech.synthesizeToFile(text, new Bundle(), file, "step") != TextToSpeech.SUCCESS
                    || !done.await(WAIT_S, TimeUnit.SECONDS)
                    || !spoken[0]) {
                return null;
            }
            return Files.readAllBytes(file.toPath());
        } catch (Exception e) {
            // The makers of phones bring their own engines. Without a voice the tones are enough.
            return null;
        } finally {
            speech.shutdown();
            if (file != null) {
                file.delete();
            }
        }
    }

    /** The person's own choice if it fits, else the best one on the phone. */
    private static Voice voiceFor(TextToSpeech speech, Locale wanted) {
        Voice chosen = speech.getVoice();
        if (fits(chosen, wanted) && sameCountry(chosen, wanted)) {
            return chosen;
        }
        Set<Voice> all = speech.getVoices();
        if (all == null) {
            return null;
        }
        Voice best = null;
        for (Voice voice : all) {
            if (fits(voice, wanted) && (best == null || rank(voice, wanted) > rank(best, wanted))) {
                best = voice;
            }
        }
        return best;
    }

    /** Speaks the language, is on the phone, and sends nothing to a server. */
    private static boolean fits(Voice voice, Locale wanted) {
        return voice != null
                && !voice.isNetworkConnectionRequired()
                && !voice.getFeatures().contains(TextToSpeech.Engine.KEY_FEATURE_NOT_INSTALLED)
                && iso3(voice.getLocale()).equals(iso3(wanted));
    }

    private static boolean sameCountry(Voice voice, Locale wanted) {
        String country = wanted.getCountry();
        if (country.isEmpty() && "Hant".equals(wanted.getScript())) {
            country = "TW";
        } else if (country.isEmpty() && "zh".equals(wanted.getLanguage())) {
            country = "CN";
        }
        String own = voice.getLocale().getCountry();
        return country.isEmpty() || country.equals(own) || country.equals(iso2(own));
    }

    private static int rank(Voice voice, Locale wanted) {
        // The quality goes up to 500.
        return voice.getQuality() + (sameCountry(voice, wanted) ? 1000 : 0);
    }

    /** Some engines say "eng", others "en". */
    private static String iso3(Locale locale) {
        try {
            return locale.getISO3Language();
        } catch (java.util.MissingResourceException e) {
            return locale.getLanguage();
        }
    }

    private static String iso2(String country) {
        for (String code : Locale.getISOCountries()) {
            if (new Locale("", code).getISO3Country().equals(country)) {
                return code;
            }
        }
        return country;
    }
}
