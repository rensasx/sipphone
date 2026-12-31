//! The own extension of a line without a mailbox, watched only to see that the PBX gets through.

use crate::LineId;
use crate::sip::line::LineTable;
use crate::sip::subscription::{
    EventPackage, Next, NotifyBody, Signal, SoFar, Trouble, Unsupported,
};

const DIALOG_INFO: &str = "application/dialog-info+xml";

/// Tells the application nothing: nobody asked for a lamp of this extension.
pub(super) struct OwnExtension {
    pub line_id: LineId,
    pub target: String,
    pub lines: LineTable,
}

impl EventPackage for OwnExtension {
    fn target(&self) -> &str {
        &self.target
    }

    fn event(&self) -> &'static str {
        "dialog"
    }

    fn accepts(&self) -> &'static [&'static str] {
        &[DIALOG_INFO]
    }

    /// That it came is all there is to know, and the router has said so already.
    fn heard(&self, notify: &NotifyBody) -> Result<Vec<Signal>, Unsupported> {
        notify.of_type(DIALOG_INFO)?;
        Ok(Vec::new())
    }

    /// Refused as well: the PBX offers nothing to check the line with.
    fn after(&self, trouble: &Trouble, _so_far: SoFar) -> Next {
        if let Trouble::Refused(failure) = trouble
            && failure.status.is_some()
        {
            self.lines.cannot_check(self.line_id);
            return Next::Never;
        }
        trouble.usual()
    }
}
