//! Network truth on iPhone and Mac: Apple's network monitor tells of every change by itself, and the
//! last thing it said is the answer (docs/TRANSPORT.md § Network truth).

use std::ffi::{CStr, c_char, c_void};
use std::sync::{Mutex, Once};

use block2::{Block, RcBlock};
use dispatch2::DispatchQueue;
use objc2::runtime::Bool;

use crate::p2p::network_transport::{OsDefaultTransport, OsNetworkSnapshot};

/// `nw_interface_type_t`
const WIFI: u32 = 1;
const CELLULAR: u32 = 2;
const WIRED: u32 = 3;
/// `nw_path_status_t`
const SATISFIED: u32 = 1;

/// Objects of Network.framework: `nw_path_monitor_t`, `nw_path_t`, `nw_interface_t`.
type Object = *mut c_void;

#[link(name = "Network", kind = "framework")]
unsafe extern "C" {
    fn nw_path_monitor_create() -> Object;
    fn nw_path_monitor_create_with_type(kind: u32) -> Object;
    fn nw_path_monitor_set_queue(monitor: Object, queue: &DispatchQueue);
    fn nw_path_monitor_set_update_handler(monitor: Object, handler: &Block<dyn Fn(Object)>);
    fn nw_path_monitor_start(monitor: Object);
    fn nw_path_get_status(path: Object) -> u32;
    fn nw_path_enumerate_interfaces(path: Object, each: &Block<dyn Fn(Object) -> Bool>);
    fn nw_interface_get_type(interface: Object) -> u32;
    fn nw_interface_get_name(interface: Object) -> *const c_char;
}

static SAID: Mutex<OsNetworkSnapshot> = Mutex::new(OsNetworkSnapshot {
    default_transport: OsDefaultTransport::None,
    internet_validated: false,
    has_internet: false,
    wifi_link_up: false,
    default_route_iface: None,
});

fn change(what: impl FnOnce(&mut OsNetworkSnapshot)) {
    what(&mut SAID.lock().unwrap_or_else(|e| e.into_inner()));
}

fn transport(kind: u32) -> Option<OsDefaultTransport> {
    match kind {
        WIFI => Some(OsDefaultTransport::Wifi),
        CELLULAR => Some(OsDefaultTransport::Cellular),
        WIRED => Some(OsDefaultTransport::Ethernet),
        // A VPN comes as "other" in front of the network that carries it.
        _ => None,
    }
}

/// The way that traffic takes now. Apple puts the interfaces in the order in which it uses them.
fn default_path(path: Object) {
    let first = std::rc::Rc::new(std::cell::RefCell::new(None));
    let found = first.clone();
    let each = RcBlock::new(move |interface: Object| {
        // SAFETY: Apple gives a whole interface, whose name lives as long as it does.
        let (kind, name) = unsafe {
            (nw_interface_get_type(interface), CStr::from_ptr(nw_interface_get_name(interface)))
        };
        let Some(kind) = transport(kind) else { return Bool::YES };
        *found.borrow_mut() = Some((kind, name.to_string_lossy().into_owned()));
        Bool::NO
    });
    // SAFETY: the path lives for the length of this call, and the block runs only inside it.
    let online = unsafe {
        nw_path_enumerate_interfaces(path, &each);
        nw_path_get_status(path) == SATISFIED
    };
    let first = first.borrow_mut().take().filter(|_| online);
    change(|said| {
        said.internet_validated = online;
        said.has_internet = online;
        said.default_transport = first.as_ref().map_or(OsDefaultTransport::None, |f| f.0);
        said.default_route_iface = first.map(|f| f.1);
    });
}

/// `monitor` runs until the app ends.
fn listen(monitor: Object, queue: &DispatchQueue, told: impl Fn(Object) + 'static) {
    let told = RcBlock::new(told);
    // SAFETY: a new monitor, which nobody releases; it copies the block and keeps the queue.
    unsafe {
        nw_path_monitor_set_queue(monitor, queue);
        nw_path_monitor_set_update_handler(monitor, &told);
        nw_path_monitor_start(monitor);
    }
}

pub(crate) fn probe_connectivity_truth() -> OsNetworkSnapshot {
    static LISTEN: Once = Once::new();
    LISTEN.call_once(|| {
        // One after the other.
        let queue = DispatchQueue::new("com.ghalbol.network", None);
        // SAFETY: both only make an object.
        let (all, wifi) = unsafe { (nw_path_monitor_create(), nw_path_monitor_create_with_type(WIFI)) };
        listen(all, &queue, default_path);
        // Wi-Fi can be connected while traffic takes another way.
        listen(wifi, &queue, |path| {
            // SAFETY: the path lives for the length of this call.
            let up = unsafe { nw_path_get_status(path) } == SATISFIED;
            change(|said| said.wifi_link_up = up);
        });
        // The first answer comes at once; without it the first look would find no network.
        std::thread::sleep(std::time::Duration::from_millis(100));
    });
    SAID.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_connected_mac_knows_its_network() {
        let said = probe_connectivity_truth();
        println!("{said:?}");
        assert_eq!(said.has_internet, said.default_transport != OsDefaultTransport::None);
        assert_eq!(said.has_internet, said.default_route_iface.is_some());
    }
}
