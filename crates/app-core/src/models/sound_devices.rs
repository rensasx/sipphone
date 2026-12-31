//! The chosen sound devices, and which of them are connected. The choice stays when a device is
//! unplugged, so that it is used again once it is back.

use super::AudioCodecSettings;

/// The start of the name that stands for whatever device the system uses.
pub(crate) const SYSTEM_DEFAULT: &str = "System Default";

/// Whether this choice can be used now. The default device of the system always can.
pub fn is_connected(chosen: &str, options: &[String]) -> bool {
    is_system_default(chosen) || options.iter().any(|option| option == chosen)
}

pub(crate) fn is_system_default(name: &str) -> bool {
    name.is_empty() || name.starts_with(SYSTEM_DEFAULT)
}

/// The device behind a name: the default one is listed as `System Default (its name)`.
pub fn device_itself(name: &str) -> &str {
    name.strip_prefix(SYSTEM_DEFAULT)
        .and_then(|rest| rest.strip_prefix(" (")?.strip_suffix(')'))
        .unwrap_or(name)
}

/// Where an incoming call rings: on the speaker chosen for calls, on a device of its own, or on
/// both. A headset that is only preferred does not count: nobody hears it ring on the desk.
#[derive(Debug, Clone)]
pub(crate) struct RingPlaces {
    pub calls: String,
    pub own: Option<String>,
    pub both: bool,
}

impl RingPlaces {
    /// The devices to ring on while these are connected; the first of them stands for the default
    /// one. A device of its own that is not connected leaves the ringing to the one of the calls.
    pub fn devices(self, connected: &[String]) -> Vec<String> {
        let now = |name: String| match connected.first() {
            Some(default) if is_system_default(&name) => default.clone(),
            _ => name,
        };
        let calls = now(self.calls);
        let own = self.own.filter(|own| is_connected(own, connected));
        let Some(own) = own.map(now) else {
            return vec![calls];
        };
        if self.both && device_itself(&own) != device_itself(&calls) {
            vec![own, calls]
        } else {
            vec![own]
        }
    }
}

impl AudioCodecSettings {
    pub(crate) fn ring_places(&self) -> RingPlaces {
        RingPlaces {
            calls: self.speaker_device.clone(),
            own: self.ring_device.clone(),
            both: self.ring_on_call_device,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where it rings with this device of the calls and this one of its own.
    fn rings_on(calls: &str, own: Option<&str>, both: bool) -> Vec<String> {
        let connected = ["System Default (Speakers)", "Speakers", "Headset"].map(String::from);
        let places = RingPlaces {
            calls: calls.to_owned(),
            own: own.map(String::from),
            both,
        };
        places.devices(&connected)
    }

    #[test]
    fn a_call_rings_where_the_user_wants_it() {
        assert_eq!(rings_on("Headset", None, false), ["Headset"]);
        assert_eq!(rings_on("Headset", None, true), ["Headset"]);
        assert_eq!(rings_on("Headset", Some("Speakers"), false), ["Speakers"]);
        let both = rings_on("Headset", Some("Speakers"), true);
        assert_eq!(both, ["Speakers", "Headset"]);
    }

    #[test]
    fn a_call_rings_even_when_the_device_for_ringing_is_unplugged() {
        assert_eq!(rings_on("Headset", Some("Gone"), false), ["Headset"]);
    }

    #[test]
    fn one_device_does_not_ring_twice() {
        // What was the default device when the user chose it does not matter any more.
        let (then, now) = ("System Default (AirPods)", "System Default (Speakers)");
        assert_eq!(rings_on("Speakers", Some(then), true), [now]);
        assert_eq!(rings_on(then, Some("Speakers"), true), ["Speakers"]);
    }
}
