//! Chooses the loudspeaker for a call that is taken off the headset, and the microphone that goes
//! with it, the same way on macOS, Windows and Linux.

use super::connection::{Kind, Part};
use crate::AudioChoice;

/// What is taken when nothing is chosen, the best first.
const ORDER: [Kind; 3] = [Kind::BuiltIn, Kind::External, Kind::Display];

/// The microphones and the speakers that are there now.
pub(super) struct Lineup<D> {
    pub microphones: Vec<Part<D>>,
    pub speakers: Vec<Part<D>>,
    /// The identifiers of the default devices of the system.
    pub default_microphone: Option<String>,
    pub default_speaker: Option<String>,
}

impl<D> Lineup<D> {
    /// The one the user chose for this, the speaker chosen for calls, the default one of the system,
    /// or the best of the others. `None` when there is only what is worn, or what leads nobody
    /// knows where.
    pub fn loudspeaker(&self, choice: &AudioChoice) -> Option<&Part<D>> {
        let own = choice.loudspeaker.as_deref();
        let own = own.and_then(|own| self.speakers.iter().find(|speaker| speaker.name == own));
        own.or_else(|| self.pick(&self.speakers, &choice.speaker, &self.default_speaker))
    }

    /// The microphone to use with `loudspeaker`: its own if it has one, otherwise one that nobody
    /// wears, since the headset may be lying on the desk.
    pub fn microphone(&self, choice: &AudioChoice, loudspeaker: &Part<D>) -> Option<&Part<D>> {
        let behind = &loudspeaker.connection.behind;
        let own = self
            .microphones
            .iter()
            .find(|microphone| behind.is_some() && microphone.connection.behind == *behind);
        own.or_else(|| {
            let default = &self.default_microphone;
            self.pick(&self.microphones, &choice.microphone, default)
        })
    }

    /// Whether a call that plays on the speaker `now` can be taken to a loudspeaker: from one that is
    /// worn, and from any other only when the user has chosen a loudspeaker.
    pub fn leads_elsewhere(&self, choice: &AudioChoice, now: &str) -> bool {
        let Some(loudspeaker) = self.loudspeaker(choice) else {
            return false;
        };
        let chosen = choice.loudspeaker.as_deref() == Some(loudspeaker.name.as_str());
        let mut speakers = self.speakers.iter();
        let is_worn = speakers.any(|speaker| speaker.id == now && self.is_worn(speaker));
        loudspeaker.id != now && (chosen || is_worn)
    }

    fn pick<'a>(
        &self,
        parts: &'a [Part<D>],
        wanted: &str,
        default: &Option<String>,
    ) -> Option<&'a Part<D>> {
        let free: Vec<&Part<D>> = parts.iter().filter(|part| !self.is_worn(part)).collect();
        let first = |fits: &dyn Fn(&Part<D>) -> bool| free.iter().copied().find(|part| fits(part));
        let unknown = |part: &Part<D>| part.connection.kind == Kind::Unknown;
        first(&|part| part.name == wanted)
            .or_else(|| {
                first(&|part| {
                    default.as_ref() == Some(&part.id) && ORDER.contains(&part.connection.kind)
                })
            })
            .or_else(|| {
                ORDER
                    .iter()
                    .find_map(|kind| first(&|part| part.connection.kind == *kind))
            })
            // Of several nobody can tell which one is real.
            .or_else(|| {
                let one = free.iter().filter(|part| unknown(part)).count() == 1;
                one.then(|| first(&unknown)).flatten()
            })
    }

    /// Worn by the user: headphones, or a device with both a microphone and a speaker.
    fn is_worn(&self, part: &Part<D>) -> bool {
        let behind = &part.connection.behind;
        let is_in = |parts: &[Part<D>]| parts.iter().any(|part| part.connection.behind == *behind);
        part.connection.kind == Kind::Worn
            || (behind.is_some() && is_in(&self.microphones) && is_in(&self.speakers))
    }
}

#[cfg(test)]
mod tests;
