//! Is there a newer version? Asked of the place the app comes from: Google Play, the Microsoft Store,
//! Apple's App Store, or, for the Linux packages, the Mac's download and an Android app that Google Play did not install,
//! one small file on ghalbol.com written with the package beside it.
//!
//! The stores answer for this person, so nobody is told of a version that they cannot get yet. The
//! question to the website carries nothing about the person or the app, and takes the way through Tor
//! when the network blocks GhalBol. Getting the version is the next step,
//! [`crate::self_update`].

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Newer {
    /// To show. Google Play does not say it.
    pub version: Option<String>,
    /// Tells this version from others.
    pub mark: String,
}

/// The newer version that can be had now. `Err`: no answer, so ask again soon. Blocks for seconds
/// without a network. `mine` is the version of this copy.
pub fn newer_version(mine: &str) -> Result<Option<Newer>, String> {
    // A development build is not in any store.
    if !crate::endpoint_guard::is_production() {
        return Ok(None);
    }
    imp::newer(mine)
}

/// Where the newer version is to be had.
pub fn open_update() -> Result<(), String> {
    imp::open()
}

/// The person does not want to see this version offered in the list of chats.
pub fn put_aside(app_namespace: &str, newer: &Newer) -> Result<(), String> {
    let cfg = crate::app_paths::storage_config_for_namespace(app_namespace);
    crate::preferences_v1::update_aside_set(&cfg, &newer.mark).map_err(|e| e.to_string())
}

pub fn is_aside(app_namespace: &str, newer: &Newer) -> bool {
    let cfg = crate::app_paths::storage_config_for_namespace(app_namespace);
    crate::preferences_v1::update_aside_get(&cfg).is_ok_and(|aside| aside == newer.mark)
}

#[cfg(target_os = "android")]
mod imp {
    use super::Newer;
    use crate::incoming_call_android::{from_play, newer_code, open_store, play_update};
    use crate::self_update::{self, Stage};

    const VERSION_URL: &str = "https://ghalbol.com/downloads/android-version.txt";

    pub fn newer(mine: &str) -> Result<Option<Newer>, String> {
        if !from_play()? {
            return super::website::newer(mine, VERSION_URL);
        }
        match newer_code()? {
            0 => Ok(None),
            code @ 1.. => {
                // Downloaded before the app was closed.
                if let Some(ready @ Stage::Ready) = play_update()? {
                    self_update::set(ready);
                }
                Ok(Some(Newer { version: None, mark: code.to_string() }))
            }
            error => Err(format!("Google Play: {error}")),
        }
    }

    pub fn open() -> Result<(), String> {
        if from_play()? {
            return open_store();
        }
        crate::links::open_page(crate::links::Page::AndroidDownload)
    }
}

#[cfg(target_os = "windows")]
mod imp {
    use super::Newer;

    /// The app's page in the Microsoft Store (docs/PUBLISH_WINDOWS_STORE.md).
    const STORE_PAGE: &str = "ms-windows-store://pdp/?ProductId=9NQPZD5HTJP9";

    pub fn newer(_mine: &str) -> Result<Option<Newer>, String> {
        let version = crate::windows_store::newer().map_err(|e| format!("Microsoft Store: {e}"))?;
        Ok(version.map(|v| Newer { mark: v.clone(), version: Some(v) }))
    }

    pub fn open() -> Result<(), String> {
        crate::links::open(STORE_PAGE)
    }
}

#[cfg(target_os = "linux")]
mod imp {
    pub fn newer(mine: &str) -> Result<Option<super::Newer>, String> {
        super::website::newer(mine, "https://ghalbol.com/downloads/linux-version.txt")
    }

    pub fn open() -> Result<(), String> {
        crate::links::open_page(crate::links::Page::LinuxDownload)
    }
}

#[cfg(target_os = "macos")]
mod imp {
    pub fn newer(mine: &str) -> Result<Option<super::Newer>, String> {
        if super::from_app_store() {
            return super::app_store::newer(mine);
        }
        super::website::newer(mine, "https://ghalbol.com/downloads/mac-version.txt")
    }

    pub fn open() -> Result<(), String> {
        if super::from_app_store() {
            return super::app_store::open();
        }
        crate::links::open_page(crate::links::Page::MacDownload)
    }
}

/// Apple's App Store leaves a receipt in the app, and lets no app out of its sandbox. Such a copy
/// may get its updates from there only.
#[cfg(target_os = "macos")]
pub(crate) fn from_app_store() -> bool {
    std::env::var_os("APP_SANDBOX_CONTAINER_ID").is_some()
        || std::env::current_exe()
            .is_ok_and(|exe| exe.ancestors().any(|folder| folder.join("_MASReceipt/receipt").exists()))
}

#[cfg(target_os = "ios")]
mod imp {
    pub use super::app_store::{newer, open};
}

/// Apple's public look-up. It says nothing of an app that is not in the store, or not yet.
#[cfg(target_vendor = "apple")]
mod app_store {
    use super::{Newer, in_app_store};
    use std::sync::atomic::{AtomicU64, Ordering};

    #[cfg(target_os = "macos")]
    const LOOK_UP: &str = "https://itunes.apple.com/lookup?bundleId=com.ghalbol&entity=macSoftware";
    #[cfg(not(target_os = "macos"))]
    const LOOK_UP: &str = "https://itunes.apple.com/lookup?bundleId=com.ghalbol";
    #[cfg(target_os = "macos")]
    const STORE: &str = "macappstore";
    #[cfg(not(target_os = "macos"))]
    const STORE: &str = "itms-apps";

    /// The number of the app in the store, as the last answer said.
    static NUMBER: AtomicU64 = AtomicU64::new(0);

    pub fn newer(mine: &str) -> Result<Option<Newer>, String> {
        // With everything about the app, such as its description in full.
        let answer = super::website::ask(LOOK_UP, 512 * 1024)?;
        let system = objc2_foundation::NSProcessInfo::processInfo().operatingSystemVersion();
        let system = [system.majorVersion, system.minorVersion, system.patchVersion].map(|n| n as u32);
        let Some((version, number)) = in_app_store(&answer, mine, system, cfg!(target_os = "macos"))? else {
            return Ok(None);
        };
        NUMBER.store(number, Ordering::Relaxed);
        Ok(Some(Newer { mark: version.clone(), version: Some(version) }))
    }

    /// Without a country: the store knows the one of this person.
    pub fn open() -> Result<(), String> {
        match NUMBER.load(Ordering::Relaxed) {
            0 => Err("no answer from the App Store yet".into()),
            number => crate::links::open(&format!("{STORE}://apps.apple.com/app/id{number}")),
        }
    }
}

/// The newer version and the app's number, out of the answer of the App Store. Not one that needs a
/// newer system than `system`, and for a Mac not the one for iPhones, which has the same name.
#[cfg(any(test, target_vendor = "apple"))]
fn in_app_store(answer: &str, mine: &str, system: [u32; 3], mac: bool) -> Result<Option<(String, u64)>, String> {
    let answer: serde_json::Value = serde_json::from_str(answer).map_err(|e| e.to_string())?;
    let apps = answer["results"].as_array().ok_or("the App Store gave another answer")?;
    Ok(apps.iter().filter(|app| (app["kind"] == "mac-software") == mac).find_map(|app| {
        let version = newer_of(mine, app["version"].as_str()?)?;
        let mut needs = app["minimumOsVersion"].as_str()?.split('.').map(|n| n.parse().unwrap_or(0));
        let needs = [(); 3].map(|()| needs.next().unwrap_or(0));
        (needs <= system).then_some((version, app["trackId"].as_u64()?))
    }))
}

#[cfg(any(target_os = "android", target_os = "linux", target_vendor = "apple"))]
mod website {
    #[cfg(not(target_os = "ios"))]
    use super::{Newer, newer_of};
    use std::io::Read;

    #[cfg(not(target_os = "ios"))]
    pub fn newer(mine: &str, url: &str) -> Result<Option<Newer>, String> {
        Ok(newer_of(mine, &ask(url, 64)?).map(|v| Newer { mark: v.clone(), version: Some(v) }))
    }

    /// At most `most` bytes of what is there.
    pub fn ask(url: &str, most: u64) -> Result<String, String> {
        use crate::reachability::{HttpDial, build_reqwest_blocking_client, tor_in_use};
        let dial = tor_in_use().map_or(HttpDial::Direct, HttpDial::Socks);
        let answer = build_reqwest_blocking_client(dial, "", false, None)?
            .get(url)
            .send()
            .and_then(|r| r.error_for_status())
            .map_err(|e| e.to_string())?;
        let mut text = String::new();
        answer.take(most).read_to_string(&mut text).map_err(|e| e.to_string())?;
        Ok(text)
    }
}

#[cfg(not(any(target_os = "android", target_os = "windows", target_os = "linux", target_vendor = "apple")))]
mod imp {
    pub fn newer(_mine: &str) -> Result<Option<super::Newer>, String> {
        Ok(None)
    }

    pub fn open() -> Result<(), String> {
        Err("this system has no place for updates".into())
    }
}

#[cfg(any(test, target_os = "android", target_os = "linux", target_vendor = "apple"))]
pub(crate) fn newer_of(mine: &str, theirs: &str) -> Option<String> {
    let theirs = theirs.trim();
    (parts(theirs)? > parts(mine)?).then(|| theirs.to_owned())
}

/// `1.10.0` as numbers. Anything else, such as a "page not found" page, is no version.
#[cfg(any(test, target_os = "android", target_os = "linux", target_vendor = "apple"))]
fn parts(version: &str) -> Option<[u32; 3]> {
    let numbers: Vec<u32> = version.split('.').map(|n| n.parse().ok()).collect::<Option<_>>()?;
    numbers.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_higher_version_is_news() {
        assert_eq!(newer_of("1.9.0", "1.10.0\n").as_deref(), Some("1.10.0"));
        assert_eq!(newer_of("1.1.0", "1.1.0"), None);
        assert_eq!(newer_of("1.1.0", "1.0.9"), None);
        assert_eq!(newer_of("1.1.0", "<!doctype html>"), None);
        assert_eq!(newer_of("1.1.0", ""), None);
    }

    #[test]
    fn the_app_store_says_what_fits_this_device() {
        let answer = |kind: &str, needs: &str| {
            format!(
                r#"{{"resultCount":1,"results":[{{"kind":"{kind}","version":"1.5.0","minimumOsVersion":"{needs}","trackId":42}}]}}"#
            )
        };
        let found = Ok(Some(("1.5.0".to_owned(), 42)));
        assert_eq!(in_app_store(&answer("software", "16.0"), "1.4.0", [16, 0, 0], false), found);
        assert_eq!(in_app_store(&answer("software", "16.0"), "1.5.0", [18, 2, 0], false), Ok(None));
        assert_eq!(in_app_store(&answer("software", "17.1"), "1.4.0", [17, 0, 3], false), Ok(None));
        assert_eq!(in_app_store(&answer("mac-software", "12.0"), "1.4.0", [26, 0, 0], true), found);
        assert_eq!(in_app_store(&answer("software", "12.0"), "1.4.0", [26, 0, 0], true), Ok(None));
        assert_eq!(in_app_store(r#"{"resultCount":0,"results":[]}"#, "1.4.0", [18, 0, 0], false), Ok(None));
        assert!(in_app_store("<html>", "1.4.0", [18, 0, 0], false).is_err());
    }
}
