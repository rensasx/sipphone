//! Puts together what the NOTIFYs of a list have told (RFC 4662 section 5.6), and turns each one into what
//! the application is told.

use std::collections::{HashMap, HashSet};

use super::resource_list::{InstanceState, ListReport, Resource};
use crate::sip::blf::dialog_info::DialogInfo;
use crate::sip::blf::dialogs::Dialogs;
use crate::sip::blf::pidf;
use crate::{ListMember, ListUpdate, Presence};

/// What a list says about its members: one event package each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum About {
    /// What they are doing.
    Lamps,
    /// Whether they can be reached.
    Reachability,
}

/// What one subscription to a list has told so far.
#[derive(Debug, Default)]
pub(super) struct Heard {
    version: Option<u32>,
    /// The calls of each instance of each member.
    calls: HashMap<(String, String), Dialogs>,
}

/// What one NOTIFY has told.
pub(super) struct Told {
    pub update: ListUpdate,
    /// For every member whose calls it told: the call that rings there and can be taken over.
    pub pickups: Vec<(String, Option<String>)>,
    /// Nothing before it was lost.
    pub is_complete: bool,
}

impl Heard {
    /// `None` when the report is not newer than the last one.
    pub fn read(&mut self, about: About, report: ListReport) -> Option<Told> {
        if self.version.is_some_and(|last| report.version <= last) {
            return None;
        }
        let next = self.version.and_then(|last| last.checked_add(1));
        let mut told = Told {
            update: ListUpdate::Unavailable,
            pickups: Vec::new(),
            is_complete: report.full || next == Some(report.version),
        };
        self.version = Some(report.version);
        if report.full {
            self.forget_all_but(&report.resources);
        }
        let member = |resource: Resource| {
            let (presence, person) = match about {
                About::Lamps => (self.lamp(&resource, &mut told), None),
                About::Reachability => (None, reachable(&resource)),
            };
            ListMember {
                presence,
                reach: person.as_ref().map(|person| person.reach),
                status: person.and_then(|person| person.status),
                number: resource.user,
                name: resource.name,
            }
        };
        let members = report.resources.into_iter().map(member).collect();
        told.update = ListUpdate::Members {
            full: report.full,
            members,
        };
        Some(told)
    }

    fn forget_all_but(&mut self, resources: &[Resource]) {
        let named: HashSet<(&str, &str)> = resources
            .iter()
            .flat_map(|resource| {
                let ids = resource.instances.iter().map(|one| one.id.as_str());
                ids.map(|id| (resource.user.as_str(), id))
            })
            .collect();
        self.calls
            .retain(|(user, id), _| named.contains(&(user.as_str(), id.as_str())));
    }

    /// The busiest state of the extension; `None` when this NOTIFY does not tell it.
    fn lamp(&mut self, resource: &Resource, told: &mut Told) -> Option<Presence> {
        let (mut presence, mut pickup) = (None, None);
        for instance in &resource.instances {
            let key = (resource.user.clone(), instance.id.clone());
            if instance.state == InstanceState::Terminated {
                self.calls.remove(&key);
            }
            let InstanceState::Active(Some(body)) = &instance.state else {
                continue;
            };
            let calls = self.calls.entry(key).or_default();
            let now = if let Some(info) = DialogInfo::parse(body) {
                // The version of the list has put full documents in order already.
                if info.is_full || !calls.is_stale(&info) {
                    told.is_complete &= calls.apply(info);
                }
                calls.presence()
            } else {
                *calls = Dialogs::default();
                Presence::Unknown
            };
            pickup = pickup.or_else(|| calls.pickup());
            presence = Some(presence.map_or(now, |before: Presence| before.max_busy(now)));
        }
        let mut states = resource.instances.iter().map(|one| &one.state);
        if !resource.instances.is_empty() && states.all(|s| *s == InstanceState::Terminated) {
            presence = Some(Presence::Unknown);
        }
        if presence.is_some() {
            told.pickups.push((resource.user.clone(), pickup));
        }
        presence
    }
}

/// Where the extension can best be reached, and what the person says; `None` when this NOTIFY does not
/// tell it.
fn reachable(resource: &Resource) -> Option<pidf::Told> {
    let documents = resource
        .instances
        .iter()
        .filter_map(|one| match &one.state {
            InstanceState::Active(body) => body.as_deref(),
            InstanceState::Pending | InstanceState::Terminated => None,
        });
    documents.map(pidf::read).reduce(|one, other| pidf::Told {
        reach: one.reach.max(other.reach),
        status: one.status.or(other.status),
    })
}

#[cfg(test)]
mod tests;
