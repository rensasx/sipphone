//! Which incoming calls do not ring.

use crate::LineId;

/// Written between the digits of a number for the eye only.
const SEPARATORS: [char; 6] = [' ', '-', '.', '(', ')', '/'];

/// Why the PBX of a line does not say whether Do Not Disturb is on there. The text is its answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoPbxDnd {
    /// It cannot do this, or not for this line. It is asked again with the next registration.
    NotOffered(String),
    /// It did not take what it was last asked for.
    Refused(String),
}

/// How long Do Not Disturb holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DndSpan {
    /// In seconds since the Unix epoch; `None`: until it is switched off.
    pub until: Option<u64>,
}

/// Whom Do Not Disturb keeps away. The default lets everybody through.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DoNotDisturb {
    /// It holds on every line.
    pub everywhere: Option<DndSpan>,
    /// It holds on these lines.
    pub lines: Vec<(LineId, DndSpan)>,
    /// Callers who ring all the same: numbers, or `user@host` of which the user counts.
    pub exceptions: Vec<String>,
}

/// The number as it is compared: the user of an address, without separators.
fn bare(number: &str) -> String {
    let user = number.split('@').next().unwrap_or(number);
    user.chars()
        .filter(|c| !SEPARATORS.contains(c))
        .collect::<String>()
        .to_ascii_lowercase()
}

impl DoNotDisturb {
    fn spans_on(&self, line_id: LineId) -> impl Iterator<Item = DndSpan> {
        let own = self.lines.iter().filter(move |(id, _)| *id == line_id);
        self.everywhere
            .into_iter()
            .chain(own.map(|(_, span)| *span))
    }

    pub fn holds_on(&self, line_id: LineId) -> bool {
        self.spans_on(line_id).next().is_some()
    }

    /// When it is over on this line, if that is known.
    pub fn until(&self, line_id: LineId) -> Option<u64> {
        let ends: Option<Vec<u64>> = self.spans_on(line_id).map(|span| span.until).collect();
        ends?.into_iter().max()
    }

    /// Whether a call from `caller` on this line is refused. A caller without a number is nobody's
    /// exception.
    pub fn refuses(&self, line_id: LineId, caller: &str) -> bool {
        if !self.holds_on(line_id) {
            return false;
        }
        let caller = bare(caller);
        caller.is_empty() || !self.exceptions.iter().any(|number| bare(number) == caller)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_holds_where_it_is_on_and_not_for_the_exceptions() {
        let (one, two) = (LineId::from_u128(1), LineId::from_u128(2));
        let mut dnd = DoNotDisturb::default();
        assert!(!dnd.refuses(one, "300"));
        dnd.lines.push((one, DndSpan::default()));
        assert!(dnd.refuses(one, "300"));
        assert!(!dnd.refuses(two, "300"), "another line");
        dnd.everywhere = Some(DndSpan::default());
        assert!(dnd.refuses(two, "300"));

        dnd.exceptions = vec![String::from("300@pbx"), String::from("+370 (600) 00-001")];
        assert!(!dnd.refuses(one, "300"));
        assert!(!dnd.refuses(two, "+37060000001"));
        assert!(dnd.refuses(one, "3001"));
        assert!(dnd.refuses(one, "30"));
    }

    #[test]
    fn its_end_is_the_last_one_that_holds() {
        let one = LineId::from_u128(1);
        let span = |until| DndSpan { until };
        for (everywhere, own, until) in [
            (None, None, None),
            (Some(span(Some(60))), None, Some(60)),
            (Some(span(Some(60))), Some(span(Some(90))), Some(90)),
            (Some(span(Some(60))), Some(span(None)), None),
            (Some(span(None)), Some(span(Some(60))), None),
        ] {
            let dnd = DoNotDisturb {
                everywhere,
                lines: own.map(|own| (one, own)).into_iter().collect(),
                exceptions: Vec::new(),
            };
            assert_eq!(dnd.until(one), until, "{everywhere:?} {own:?}");
        }
    }

    #[test]
    fn nobody_gets_through_without_a_number() {
        let dnd = DoNotDisturb {
            everywhere: Some(DndSpan::default()),
            lines: Vec::new(),
            exceptions: vec![String::new(), String::from("@pbx"), String::from("-")],
        };
        assert!(dnd.refuses(LineId::from_u128(1), ""));
    }
}
