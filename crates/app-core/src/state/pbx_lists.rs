//! The lists of the selected line's PBX: who is on it, and which calls are parked there.

use sip_core::{ListMember, ListUpdate, PbxList};

use super::*;
use crate::models::{ExtensionList, ParkingPlace, address_on, line_serves, user_of};

impl AppState {
    /// The places for parked calls; `None` when the PBX does not list them.
    pub fn parking_places(&self) -> Option<&[ParkingPlace]> {
        self.parking.as_deref()
    }

    /// The places that hold a call now.
    pub fn parked_calls(&self) -> impl Iterator<Item = &ParkingPlace> {
        let places = self.parking.iter().flatten();
        places.filter(|place| place.taken_since.is_some())
    }

    /// Lets a test of a shell show parking places, some of them taken.
    #[cfg(any(test, feature = "test-support"))]
    pub fn show_parking_for_test(&mut self, line_id: LineId, places: &[&str], taken: &[&str]) {
        self.begin_lists(Some(line_id), &[PbxList::Parking]);
        let member = |number: &&str| ListMember {
            number: (*number).to_owned(),
            name: None,
            presence: Some(if taken.contains(number) {
                Presence::Busy
            } else {
                Presence::Available
            }),
            reach: None,
            status: None,
        };
        let update = ListUpdate::Members {
            full: true,
            members: places.iter().map(member).collect(),
        };
        self.on_list(line_id, PbxList::Parking, update);
    }

    /// The user's contacts: what is saved and exported.
    pub(crate) fn own_contacts(&self) -> Vec<Contact> {
        let own = self.contacts.iter().filter(|c| !c.from_pbx);
        own.cloned().collect()
    }

    /// Replaces the user's contacts and keeps the extensions the PBX named.
    pub(super) fn set_own_contacts(&mut self, own: Vec<Contact>) {
        self.next_contact_id = own.iter().map(|c| c.id).max().unwrap_or(0) + 1;
        let shown = std::mem::take(&mut self.contacts);
        self.contacts = Contact::merge(own, shown);
        for contact in self.contacts.iter_mut().filter(|c| c.from_pbx) {
            contact.id = self.next_contact_id;
            self.next_contact_id += 1;
        }
    }

    /// The contacts that need a subscription of their own.
    pub(crate) fn contacts_watched_alone(&self) -> impl Iterator<Item = &Contact> {
        let list = self.extension_list;
        self.contacts.iter().filter(move |contact| match list {
            ExtensionList::Asked => false,
            ExtensionList::Offered => !contact.listed,
            ExtensionList::WithoutPresence | ExtensionList::Missing => true,
        })
    }

    /// The numbers whose lamps the list keeps true.
    pub(crate) fn listed_numbers(&self) -> Vec<String> {
        let listed = self.contacts.iter().filter(|c| c.listed);
        listed.map(|c| c.number.clone()).collect()
    }

    /// The lists are asked for anew: what they said before is not known any more. The names stay
    /// while the PBX is the same.
    pub(crate) fn begin_lists(&mut self, line_id: Option<LineId>, asked: &[PbxList]) {
        if self.lists_line != line_id {
            let line = self.line_by_id(line_id).cloned();
            let on_its_pbx = |c: &Contact| line.as_ref().is_some_and(|l| line_serves(l, &c.number));
            self.contacts.retain(|c| !c.from_pbx || on_its_pbx(c));
        }
        self.lists_line = line_id;
        // The places of the same PBX stay until it tells them again, so a parked call keeps its time.
        let line = self.line_by_id(line_id).cloned();
        let stays = |place: &ParkingPlace| {
            asked.contains(&PbxList::Parking)
                && line.as_ref().is_some_and(|l| line_serves(l, &place.number))
        };
        self.parking = self
            .parking
            .take()
            .filter(|places| places.iter().all(stays));
        for contact in self.contacts.iter_mut().filter(|c| c.listed) {
            contact.listed = false;
            contact.forget_state();
        }
        self.extension_list = if asked.contains(&PbxList::Extensions) {
            ExtensionList::Asked
        } else {
            ExtensionList::Missing
        };
    }

    pub(super) fn on_list(&mut self, line_id: LineId, list: PbxList, update: ListUpdate) {
        // Only the selected line is asked; a report of another one is late.
        if self.lists_line != Some(line_id) {
            return;
        }
        let Some(line) = self.current_line().filter(|l| l.id == line_id).cloned() else {
            return;
        };
        match (list, update) {
            (PbxList::Extensions, ListUpdate::Members { full, members }) => {
                self.on_extensions(&line, full, members);
            }
            (PbxList::Extensions, ListUpdate::WithoutPresence) => {
                self.extension_list = match self.extension_list {
                    ExtensionList::Missing => ExtensionList::Missing,
                    _ => ExtensionList::WithoutPresence,
                };
            }
            (PbxList::Extensions, ListUpdate::Unavailable) => {
                self.extension_list = ExtensionList::Missing;
                self.contacts.retain(|c| !c.from_pbx);
                for contact in &mut self.contacts {
                    contact.listed = false;
                }
            }
            (PbxList::Parking, ListUpdate::Members { full, members }) => {
                self.on_parking(&line, full, members);
            }
            (PbxList::Parking, _) => self.parking = None,
        }
    }

    fn on_extensions(&mut self, line: &SipLine, full: bool, members: Vec<ListMember>) {
        // The list of who can be reached may come first; it says nothing about the lamps.
        let tells_lamps = members.iter().any(|m| m.presence.is_some());
        if tells_lamps
            && matches!(
                self.extension_list,
                ExtensionList::Asked | ExtensionList::Missing
            )
        {
            self.extension_list = ExtensionList::Offered;
        }
        if full && tells_lamps {
            let is_member = |c: &Contact| members.iter().any(|m| is_extension(line, c, &m.number));
            self.contacts.retain(|c| !c.from_pbx || is_member(c));
            for contact in &mut self.contacts {
                contact.listed = contact.listed && is_member(contact);
            }
        }
        for member in members {
            self.on_extension(line, member);
        }
    }

    fn on_extension(&mut self, line: &SipLine, member: ListMember) {
        let ListMember {
            number,
            name,
            presence,
            reach,
            status,
        } = member;
        if !self.contacts.iter().any(|c| is_extension(line, c, &number)) {
            let name = name.clone().unwrap_or_else(|| number.clone());
            let address = address_on(line, &number);
            let id = self.next_contact_id;
            self.next_contact_id += 1;
            self.contacts.push(Contact::named_by_pbx(id, name, address));
        }
        let same = self.contacts.iter_mut();
        for contact in same.filter(|c| is_extension(line, c, &number)) {
            contact.listed = true;
            if let Some(name) = name.as_ref().filter(|_| contact.from_pbx) {
                contact.name.clone_from(name);
            }
            if let Some(presence) = presence {
                contact.show_lamp(presence, None);
            }
            if let Some(reach) = reach {
                contact.show_reach(reach, status.clone());
            }
        }
    }

    fn on_parking(&mut self, line: &SipLine, full: bool, members: Vec<ListMember>) {
        let mut places = self.parking.take().unwrap_or_default();
        if full {
            places.retain(|p| members.iter().any(|m| m.number == user_of(&p.number)));
        }
        for member in members {
            let place = match places
                .iter()
                .position(|p| user_of(&p.number) == member.number)
            {
                Some(known) => &mut places[known],
                None => {
                    places.push(ParkingPlace {
                        number: address_on(line, &member.number),
                        name: None,
                        taken_since: None,
                    });
                    let last = places.len() - 1;
                    &mut places[last]
                }
            };
            place.name = member.name.or(place.name.take());
            place.taken_since = match member.presence {
                Some(presence) if presence.is_in_use() => {
                    place.taken_since.or_else(|| Some(Instant::now()))
                }
                Some(_) => None,
                None => place.taken_since,
            };
        }
        self.parking = Some(places);
    }
}

/// The contact is this extension of the line's PBX.
fn is_extension(line: &SipLine, contact: &Contact, extension: &str) -> bool {
    line_serves(line, &contact.number)
        && user_of(&contact.number)
            .trim()
            .eq_ignore_ascii_case(extension)
}

#[cfg(test)]
mod tests;
