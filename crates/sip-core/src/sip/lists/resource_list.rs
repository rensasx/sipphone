//! Resource lists (RFC 4662): one NOTIFY that tells the state of many extensions. Its body is
//! `multipart/related`: an `application/rlmi+xml` index, and one part per resource with a state.

use std::collections::HashMap;

use crate::contract::{MAX_NAME_CHARS, one_line};
use crate::sip::message::multipart::{Part, bare_id, is_type, parameter, parts_of};

/// How deep lists may stand inside lists; deeper ones are ignored.
const MAX_DEPTH: usize = 4;

/// The media type of a list NOTIFY.
pub(crate) const LIST_TYPE: &str = "multipart/related";
const INDEX_TYPE: &str = "application/rlmi+xml";

/// One NOTIFY of a list.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ListReport {
    /// Grows by one with every NOTIFY of the subscription.
    pub version: u32,
    /// Every resource of the list is named; otherwise only those that changed.
    pub full: bool,
    pub resources: Vec<Resource>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Resource {
    /// The user part of its address: the extension.
    pub user: String,
    pub name: Option<String>,
    pub instances: Vec<Instance>,
}

/// One subscription of the notifier to the resource; a forked one has several.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Instance {
    /// Unique among those of the resource.
    pub id: String,
    pub state: InstanceState,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum InstanceState {
    /// Active, with the state document if this NOTIFY carries one.
    Active(Option<String>),
    Pending,
    /// The state is not available (no such resource, refused, ...).
    Terminated,
}

/// Reads the body of a list NOTIFY; `None` when it is not a valid one.
pub(crate) fn parse(content_type: &str, body: &str) -> Option<ListReport> {
    parse_nested(content_type, body, 0)
}

fn parse_nested(content_type: &str, body: &str, depth: usize) -> Option<ListReport> {
    if depth >= MAX_DEPTH || !is_type(content_type, LIST_TYPE) {
        return None;
    }
    let mut parts = parts_of(content_type, body)?;
    // `start` names the index; without it the first part is the index (RFC 2387).
    let index = parameter(content_type, "start")
        .and_then(|start| {
            let start = bare_id(&start);
            parts
                .iter()
                .position(|p| p.id.as_deref() == Some(start.as_str()))
        })
        .unwrap_or(0);
    if index >= parts.len() {
        return None;
    }
    let index = parts.swap_remove(index);
    if !is_type(&index.content_type, INDEX_TYPE) {
        return None;
    }
    let mut states: HashMap<String, Part> = parts
        .into_iter()
        .filter_map(|part| Some((part.id.clone()?, part)))
        .collect();
    read_index(&index.body, &mut states, depth)
}

/// Each of `states` is taken out by the instance that names it: its `cid` is the part that holds the
/// state of that very instance (RFC 4662). Otherwise a small message in which many name the same
/// list would become a huge one.
fn read_index(xml: &str, states: &mut HashMap<String, Part>, depth: usize) -> Option<ListReport> {
    let document = roxmltree::Document::parse(xml.trim_start_matches('\u{feff}').trim()).ok()?;
    let list = document.root_element();
    if list.tag_name().name() != "list" {
        return None;
    }
    let mut resources = Vec::new();
    for node in children(list, "resource") {
        let nested = children(node, "instance")
            .filter_map(|instance| instance.attribute("cid").map(bare_id))
            .find(|id| (states.get(id)).is_some_and(|part| is_type(&part.content_type, LIST_TYPE)));
        if let Some(part) = nested.and_then(|id| states.remove(&id)) {
            // The resource is a list itself: its members stand in its place.
            let inner = parse_nested(&part.content_type, &part.body, depth + 1);
            resources.extend(inner.into_iter().flat_map(|report| report.resources));
            continue;
        }
        let Some(user) = node.attribute("uri").and_then(user_of) else {
            continue;
        };
        let instances = children(node, "instance")
            .map(|instance| Instance {
                id: instance.attribute("id").unwrap_or_default().to_owned(),
                state: match instance.attribute("state") {
                    Some("active") => InstanceState::Active(
                        instance
                            .attribute("cid")
                            .and_then(|id| states.remove(&bare_id(id)))
                            .map(|part| part.body),
                    ),
                    Some("pending") => InstanceState::Pending,
                    _ => InstanceState::Terminated,
                },
            })
            .collect();
        let name = children(node, "name")
            .filter_map(|name| name.text())
            .map(|name| one_line(name, MAX_NAME_CHARS))
            .find(|name| !name.is_empty());
        resources.push(Resource {
            user,
            name,
            instances,
        });
    }
    Some(ListReport {
        version: list.attribute("version")?.trim().parse().ok()?,
        full: matches!(
            list.attribute("fullState").map(str::trim),
            Some("true" | "1")
        ),
        resources,
    })
}

fn children<'a, 'input>(
    node: roxmltree::Node<'a, 'input>,
    name: &'static str,
) -> impl Iterator<Item = roxmltree::Node<'a, 'input>> {
    node.children()
        .filter(move |child| child.is_element() && child.tag_name().name() == name)
}

/// `701` of `sip:701@pbx.example;transport=tls`.
fn user_of(uri: &str) -> Option<String> {
    let (_, address) = uri.trim().split_once(':')?;
    let user = address.split(['@', ';', '?']).next()?;
    let user = user.split(':').next()?.trim();
    // It is watched and dialed later, so it must not break out of a SIP URI.
    let unusable = |c: char| c.is_control() || c.is_whitespace() || matches!(c, '<' | '>' | '"');
    (!user.is_empty() && !user.contains(unusable)).then(|| user.to_owned())
}

#[cfg(test)]
mod tests;
