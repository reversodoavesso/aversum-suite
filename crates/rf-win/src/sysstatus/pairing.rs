//! New Bluetooth devices: finding those that ask to be paired, pairing one, and forgetting one.
//!
//! The search runs while its [`Search`] lives. The radio is busy meanwhile, so it is only for a list on screen.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use windows::Devices::Bluetooth::{BluetoothDevice, BluetoothLEDevice};
use windows::Devices::Enumeration::{
    DeviceInformation, DeviceInformationCustomPairing, DeviceInformationUpdate, DevicePairingKinds, DevicePairingRequestedEventArgs, DevicePairingResultStatus,
    DeviceUnpairingResultStatus, DeviceWatcher,
};
use windows::Foundation::TypedEventHandler;
use windows::core::HSTRING;

use super::{btaudio::address_of_winrt_id, init_mta};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// Windows' id, for [`pair`].
    pub id: String,
    pub name: String,
}

/// A phone answers twice, as a classic and as a low energy device, with one address. The classic one has the sound. Those with no name
/// are left out: nobody could tell which one they are.
fn listed<'a>(all: impl Iterator<Item = (&'a str, &'a str)>) -> Vec<Found> {
    let mut out: Vec<Found> = Vec::new();
    for (id, name) in all.filter(|(_, name)| !name.trim().is_empty()) {
        let found = Found { id: id.into(), name: name.trim().into() };
        let address = address_of_winrt_id(id);
        match out.iter_mut().find(|o| address.is_some() && address_of_winrt_id(&o.id) == address) {
            Some(same) if same.id.starts_with("BluetoothLE") => *same = found,
            Some(_) => {}
            None => out.push(found),
        }
    }
    out.sort_by_key(|f| f.name.to_lowercase());
    out
}

pub struct Search {
    watchers: Vec<DeviceWatcher>,
}

impl Drop for Search {
    fn drop(&mut self) {
        for w in &self.watchers {
            let _ = w.Stop();
        }
    }
}

type All = Arc<Mutex<BTreeMap<String, DeviceInformation>>>;

/// Blocks for a moment. `told` gets the whole list whenever it changes, on a thread of Windows'.
pub fn search(told: impl Fn(Vec<Found>) + Send + Sync + 'static) -> windows::core::Result<Search> {
    init_mta();
    let all: All = Arc::default();
    let last = Mutex::new(Vec::new());
    let tell = Arc::new({
        let all = all.clone();
        move || {
            // (held while it tells, so that an older list never comes after a newer one)
            let mut last = last.lock().unwrap_or_else(|e| e.into_inner());
            let texts: Vec<(String, String)> = {
                let all = all.lock().unwrap_or_else(|e| e.into_inner());
                all.iter().filter_map(|(id, d)| Some((id.clone(), d.Name().ok()?.to_string()))).collect()
            };
            let now = listed(texts.iter().map(|(i, n)| (i.as_str(), n.as_str())));
            if *last != now {
                last.clone_from(&now);
                told(now);
            }
        }
    });
    let mut search = Search { watchers: Vec::new() };
    for selector in [BluetoothDevice::GetDeviceSelectorFromPairingState(false)?, BluetoothLEDevice::GetDeviceSelectorFromPairingState(false)?] {
        let w = DeviceInformation::CreateWatcherAqsFilter(&selector)?;
        let (seen, say) = (all.clone(), tell.clone());
        w.Added(&TypedEventHandler::<DeviceWatcher, DeviceInformation>::new(move |_, d| {
            if let Some(d) = d.as_ref() {
                seen.lock().unwrap_or_else(|e| e.into_inner()).insert(d.Id()?.to_string(), d.clone());
                say();
            }
            Ok(())
        }))?;
        // The name often comes after the device.
        let (seen, say) = (all.clone(), tell.clone());
        w.Updated(&TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, u| {
            if let Some(u) = u.as_ref() {
                if let Some(d) = seen.lock().unwrap_or_else(|e| e.into_inner()).get(&u.Id()?.to_string()) {
                    d.Update(u)?;
                }
                say();
            }
            Ok(())
        }))?;
        let (seen, say) = (all.clone(), tell.clone());
        w.Removed(&TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, u| {
            if let Some(u) = u.as_ref() {
                seen.lock().unwrap_or_else(|e| e.into_inner()).remove(&u.Id()?.to_string());
                say();
            }
            Ok(())
        }))?;
        w.Start()?;
        search.watchers.push(w);
    }
    Ok(search)
}

/// What the device wants of the user before it pairs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Type this on the device, such as a keyboard. Nothing to answer.
    Show(String),
    /// Whether the device shows the same number.
    Same(String),
    /// The code that the device shows, or that is printed on it.
    Code,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// Not in pairing mode, or gone.
    NotReady,
    WrongCode,
    TimedOut,
    /// By the user, here or on the device.
    Refused,
    Other(String),
}

fn failure(s: DevicePairingResultStatus) -> Option<Failure> {
    use DevicePairingResultStatus as S;
    Some(match s {
        S::Paired | S::AlreadyPaired => return None,
        S::NotReadyToPair | S::NotPaired | S::HardwareFailure | S::ConnectionRejected => Failure::NotReady,
        S::AuthenticationFailure | S::InvalidCeremonyData => Failure::WrongCode,
        S::AuthenticationTimeout => Failure::TimedOut,
        S::RejectedByHandler | S::PairingCanceled | S::AuthenticationNotAllowed => Failure::Refused,
        other => Failure::Other(format!("pairing status {}", other.0)),
    })
}

/// Pairs. Blocks until the device answered, up to a minute. `ask` runs on a thread of Windows' and may block: it gives the code, or
/// anything for a yes, or none for a no.
pub fn pair(id: &str, ask: impl Fn(Ask) -> Option<String> + Send + Sync + 'static) -> Result<(), Failure> {
    init_mta();
    let other = |e: windows::core::Error| Failure::Other(e.to_string());
    let custom = DeviceInformation::CreateFromIdAsync(&HSTRING::from(id)).and_then(|op| op.join()).and_then(|d| d.Pairing()).and_then(|p| p.Custom()).map_err(other)?;
    let token = custom
        .PairingRequested(&TypedEventHandler::<DeviceInformationCustomPairing, DevicePairingRequestedEventArgs>::new(move |_, args| {
            let Some(args) = args.as_ref() else { return Ok(()) };
            match args.PairingKind()? {
                // The user has just asked for it.
                DevicePairingKinds::ConfirmOnly => args.Accept(),
                DevicePairingKinds::DisplayPin => {
                    ask(Ask::Show(args.Pin()?.to_string()));
                    args.Accept()
                }
                DevicePairingKinds::ConfirmPinMatch => ask(Ask::Same(args.Pin()?.to_string())).map_or(Ok(()), |_| args.Accept()),
                DevicePairingKinds::ProvidePin => ask(Ask::Code).map_or(Ok(()), |code| args.AcceptWithPin(&HSTRING::from(code))),
                _ => Ok(()),
            }
        }))
        .map_err(other)?;
    let kinds = DevicePairingKinds::ConfirmOnly | DevicePairingKinds::DisplayPin | DevicePairingKinds::ConfirmPinMatch | DevicePairingKinds::ProvidePin;
    let done = custom.PairAsync(kinds).and_then(|op| op.join()).and_then(|r| r.Status());
    let _ = custom.RemovePairingRequested(token);
    failure(done.map_err(other)?).map_or(Ok(()), Err)
}

/// Forgets the paired device of this address (twelve hex digits), on both of its sides. Blocks.
pub fn unpair(address: &str) -> Result<(), String> {
    init_mta();
    let mut gone = 0;
    for selector in [BluetoothDevice::GetDeviceSelectorFromPairingState(true), BluetoothLEDevice::GetDeviceSelectorFromPairingState(true)] {
        let paired = selector.and_then(|s| DeviceInformation::FindAllAsyncAqsFilter(&s)).and_then(|op| op.join()).map_err(|e| e.to_string())?;
        for d in paired {
            let same = d.Id().is_ok_and(|id| address_of_winrt_id(&id.to_string()).is_some_and(|a| a.eq_ignore_ascii_case(address)));
            if !same {
                continue;
            }
            let status = d.Pairing().and_then(|p| p.UnpairAsync()).and_then(|op| op.join()).and_then(|r| r.Status()).map_err(|e| e.to_string())?;
            if !matches!(status, DeviceUnpairingResultStatus::Unpaired | DeviceUnpairingResultStatus::AlreadyUnpaired) {
                return Err(format!("unpairing status {}", status.0));
            }
            gone += 1;
        }
    }
    if gone > 0 { Ok(()) } else { Err("the device is not paired".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_seen_twice_is_one_and_the_nameless_are_left_out() {
        let classic = "Bluetooth#Bluetooth00:1a:7d:da:71:13-94:db:56:ab:cd:ef";
        let low = "BluetoothLE#BluetoothLE00:1a:7d:da:71:13-94:db:56:ab:cd:ef";
        let other = "BluetoothLE#BluetoothLE00:1a:7d:da:71:13-f0:0d:ca:fe:00:01";
        let ids = |all: &[(&str, &str)]| listed(all.iter().copied()).into_iter().map(|f| (f.id, f.name)).collect::<Vec<_>>();
        let fone = [(classic.to_string(), "Fone".to_string())];
        assert_eq!(ids(&[(classic, "Fone"), (low, "LE-Fone"), (other, " ")]), fone);
        assert_eq!(ids(&[(low, "LE-Fone"), (classic, "Fone")]), fone);
        assert_eq!(ids(&[(other, "teclado"), (classic, "Fone")]).len(), 2);
    }

    #[test]
    fn a_device_that_was_paired_already_is_no_failure() {
        assert_eq!(failure(DevicePairingResultStatus::AlreadyPaired), None);
        assert_eq!(failure(DevicePairingResultStatus::RejectedByHandler), Some(Failure::Refused));
    }

    #[test]
    #[ignore = "looks for devices with the radio of the PC it runs on; run by hand"]
    fn what_is_nearby() {
        let (tx, rx) = std::sync::mpsc::channel();
        let search = search(move |all| drop(tx.send(all.len()))).unwrap();
        std::thread::sleep(std::time::Duration::from_secs(15));
        drop(search);
        println!("lists of these lengths: {:?}", rx.iter().collect::<Vec<_>>());
    }
}
