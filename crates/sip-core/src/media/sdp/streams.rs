//! The `m=` lines of a call. We use one of them for the audio and refuse the rest, such as video, but
//! each keeps its place: an answer has as many lines as the offer and a later offer never has fewer
//! (RFC 3264 sections 6 and 8).

use super::Profile;
use super::reader::bad;
use crate::error::SipResult;

/// An `m=` line taken apart.
pub(super) struct MediaLine<'a> {
    kind: &'a str,
    pub port: u16,
    protocol: &'a str,
    pub formats: Vec<&'a str>,
}

impl<'a> MediaLine<'a> {
    pub fn parse(value: &'a str) -> SipResult<Self> {
        let mut parts = value.split_whitespace();
        let (Some(kind), Some(port), Some(protocol)) = (parts.next(), parts.next(), parts.next())
        else {
            return Err(bad("m= line"));
        };
        let port = port.split('/').next().and_then(|port| port.parse().ok());
        Ok(Self {
            kind,
            port: port.ok_or_else(|| bad("m= port"))?,
            protocol,
            formats: parts.collect(),
        })
    }

    /// How the media is carried; `None` for a way we do not know.
    pub fn profile(&self) -> Option<Profile> {
        Profile::from_name(self.protocol)
    }

    fn is_audio(&self) -> bool {
        self.kind == "audio"
    }

    /// The same line refused: with port 0, but still with its formats (RFC 3264 section 6).
    fn refused(&self) -> String {
        let formats = self.formats.join(" ");
        format!("{} 0 {} {formats}", self.kind, self.protocol)
    }
}

/// Which `m=` line of a description is the audio to use: the first one that is switched on and
/// carried in a way we know, otherwise the first audio there is.
pub(super) fn usable_audio(body: &str) -> SipResult<usize> {
    let lines = body
        .lines()
        .filter_map(|line| line.trim().strip_prefix("m="))
        .map(MediaLine::parse)
        .collect::<SipResult<Vec<_>>>()?;
    lines
        .iter()
        .position(|line| line.is_audio() && line.port != 0 && line.profile().is_some())
        .or_else(|| lines.iter().position(MediaLine::is_audio))
        .ok_or_else(|| bad("no audio media section"))
}

/// The refused lines, in front of the audio and behind it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OtherStreams {
    before: Vec<String>,
    after: Vec<String>,
}

impl OtherStreams {
    pub(super) fn push_before(&mut self, value: &str) -> SipResult<()> {
        self.before.push(MediaLine::parse(value)?.refused());
        Ok(())
    }

    pub(super) fn push_after(&mut self, value: &str) -> SipResult<()> {
        self.after.push(MediaLine::parse(value)?.refused());
        Ok(())
    }

    pub(super) fn render_before(&self, out: &mut String) {
        render(&self.before, out);
    }

    pub(super) fn render_after(&self, out: &mut String) {
        render(&self.after, out);
    }
}

fn render(lines: &[String], out: &mut String) {
    for line in lines {
        out.push_str(&format!("m={line}\r\n"));
    }
}
