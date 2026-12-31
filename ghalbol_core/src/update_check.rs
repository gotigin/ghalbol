//! Is there a newer version? Asked of the place the app comes from: Google Play, the Microsoft Store,
//! or, for the Linux packages, the Mac's download and an Android app that Google Play did not install,
//! one small file on ghalbol.com written with the package beside it.
//!
//! The stores answer for this person, so nobody is told of a version that they cannot get yet. The
//! question to the website carries nothing about the person or the app, and takes the way through Tor
//! when the network blocks GhalBol. The app never downloads or installs anything by itself.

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
    use crate::incoming_call_android::{from_play, newer_code, open_store};

    const VERSION_URL: &str = "https://ghalbol.com/downloads/android-version.txt";

    pub fn newer(mine: &str) -> Result<Option<Newer>, String> {
        if !from_play()? {
            return super::website::newer(mine, VERSION_URL);
        }
        match newer_code()? {
            0 => Ok(None),
            code @ 1.. => Ok(Some(Newer { version: None, mark: code.to_string() })),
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
        if from_app_store() {
            return Ok(None);
        }
        super::website::newer(mine, "https://ghalbol.com/downloads/mac-version.txt")
    }

    /// Apple's App Store brings its own updates, and leaves a receipt in the app.
    fn from_app_store() -> bool {
        std::env::current_exe()
            .is_ok_and(|exe| exe.ancestors().any(|folder| folder.join("_MASReceipt/receipt").exists()))
    }

    pub fn open() -> Result<(), String> {
        crate::links::open_page(crate::links::Page::MacDownload)
    }
}

#[cfg(any(target_os = "android", target_os = "linux", target_os = "macos"))]
mod website {
    use super::{Newer, newer_of};
    use std::io::Read;

    const HOST: &str = "ghalbol.com";

    pub fn newer(mine: &str, url: &str) -> Result<Option<Newer>, String> {
        Ok(newer_of(mine, &ask(url)?).map(|v| Newer { mark: v.clone(), version: Some(v) }))
    }

    fn ask(url: &str) -> Result<String, String> {
        use crate::reachability::{HttpDial, build_reqwest_blocking_client, tor_in_use};
        let dial = tor_in_use().map_or(HttpDial::Direct, HttpDial::Socks);
        let answer = build_reqwest_blocking_client(dial, HOST, false, None)?
            .get(url)
            .send()
            .and_then(|r| r.error_for_status())
            .map_err(|e| e.to_string())?;
        let mut text = String::new();
        answer.take(64).read_to_string(&mut text).map_err(|e| e.to_string())?;
        Ok(text)
    }
}

#[cfg(not(any(target_os = "android", target_os = "windows", target_os = "linux", target_os = "macos")))]
mod imp {
    pub fn newer(_mine: &str) -> Result<Option<super::Newer>, String> {
        Ok(None)
    }

    pub fn open() -> Result<(), String> {
        Err("this system has no place for updates".into())
    }
}

#[cfg(any(test, target_os = "android", target_os = "linux", target_os = "macos"))]
fn newer_of(mine: &str, theirs: &str) -> Option<String> {
    let theirs = theirs.trim();
    (parts(theirs)? > parts(mine)?).then(|| theirs.to_owned())
}

/// `1.10.0` as numbers. Anything else, such as a "page not found" page, is no version.
#[cfg(any(test, target_os = "android", target_os = "linux", target_os = "macos"))]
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
}
