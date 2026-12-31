//! Reads the documents that tell what an extension is doing (`application/dialog-info+xml`, RFC 4235).

use roxmltree::Node;

use crate::Presence;

/// One document: every call of the extension, or only those that changed.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct DialogInfo {
    /// Grows by one with every document of a subscription.
    pub version: Option<u32>,
    pub is_full: bool,
    pub dialogs: Vec<Dialog>,
}

/// One call of the extension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Dialog {
    pub id: String,
    pub phase: Phase,
    /// The extension plays nothing of what it receives: it has put the call on hold (section 5.2).
    /// `None`: this document does not say.
    pub is_held: Option<bool>,
    /// The RFC 3891 `Replaces` value (`<call-id>;to-tag=<local>;from-tag=<remote>`) that takes the call
    /// over while it rings there.
    pub pickup: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    /// The extension calls somebody who has not answered yet.
    Calling,
    /// Somebody calls the extension.
    Ringing,
    Answered,
    Ended,
}

impl DialogInfo {
    /// `None` when it is no such document.
    pub fn parse(body: &str) -> Option<Self> {
        let document = roxmltree::Document::parse(body.trim_start_matches('\u{feff}').trim());
        let document = document
            .inspect_err(|err| tracing::warn!(%err, "cannot read a dialog-info document"))
            .ok()?;
        let root = document.root_element();
        if root.tag_name().name() != "dialog-info" {
            return None;
        }
        let version = root.attribute("version");
        Some(Self {
            version: version.and_then(|version| version.trim().parse().ok()),
            is_full: root.attribute("state").map(str::trim) != Some("partial"),
            dialogs: children(root, "dialog").map(Dialog::read).collect(),
        })
    }
}

impl Dialog {
    fn read(node: Node<'_, '_>) -> Self {
        let phase = phase(node);
        Self {
            id: node.attribute("id").unwrap_or_default().to_owned(),
            phase,
            is_held: is_held(node),
            pickup: pickup(node).filter(|_| phase == Phase::Ringing),
        }
    }

    pub fn presence(&self) -> Presence {
        match self.phase {
            Phase::Calling => Presence::Calling,
            Phase::Ringing => Presence::Ringing,
            Phase::Answered if self.is_held == Some(true) => Presence::OnHold,
            Phase::Answered => Presence::Busy,
            Phase::Ended => Presence::Available,
        }
    }
}

fn children<'a, 'input>(
    node: Node<'a, 'input>,
    name: &'static str,
) -> impl Iterator<Item = Node<'a, 'input>> {
    node.children()
        .filter(move |child| child.is_element() && child.tag_name().name() == name)
}

fn state_of(dialog: Node<'_, '_>) -> String {
    let state = children(dialog, "state").find_map(|state| state.text());
    state.unwrap_or_default().trim().to_ascii_lowercase()
}

/// RFC 4235 section 3.7.1: the same states are used for a call to the extension and for one from it; only
/// `direction` (section 4.1.1) tells them apart.
fn phase(dialog: Node<'_, '_>) -> Phase {
    let is_from_here = dialog.attribute("direction").map(str::trim) == Some("initiator");
    match state_of(dialog).as_str() {
        "trying" | "proceeding" | "early" if is_from_here => Phase::Calling,
        // Section 6.2: a phone that is off the hook, before it calls anybody.
        "trying" if !dialog.has_attribute("direction") => Phase::Calling,
        "trying" | "proceeding" | "early" => Phase::Ringing,
        "" | "terminated" => Phase::Ended,
        // `confirmed`, and a state that a server adds of its own: the extension is in use.
        _ => Phase::Answered,
    }
}

/// Section 4.1.6.2: without a `target` nothing is said about it. The parameter is looked for in all of
/// `local`, since the examples of section 6.2 have it beside the target.
fn is_held(dialog: Node<'_, '_>) -> Option<bool> {
    let local = children(dialog, "local").next()?;
    children(local, "target").next()?;
    let rendering = local.descendants().find(|node| {
        let name = node.attribute("pname").unwrap_or_default().trim();
        name.trim_start_matches('+') == "sip.rendering"
    });
    // Asterisk writes `pvalue` where the RFC has `pval`.
    let value = rendering.and_then(|node| node.attribute("pval").or(node.attribute("pvalue")));
    Some(value.is_some_and(|value| value.trim().eq_ignore_ascii_case("no")))
}

/// Only an early dialog has both tags and can still be taken over.
fn pickup(dialog: Node<'_, '_>) -> Option<String> {
    if state_of(dialog) != "early" {
        return None;
    }
    let value = |name| dialog.attribute(name).filter(|value| fits_header(value));
    let (call_id, local, remote) = (value("call-id")?, value("local-tag")?, value("remote-tag")?);
    Some(format!("{call_id};to-tag={local};from-tag={remote}"))
}

/// Whether a value of the body can stand in a `Replaces` header: nothing in it may end the value or
/// the line and start something of its own.
fn fits_header(value: &str) -> bool {
    !value.is_empty()
        && !value.contains(|c: char| c.is_control() || c.is_whitespace() || matches!(c, ';' | ','))
}

#[cfg(test)]
mod tests;
