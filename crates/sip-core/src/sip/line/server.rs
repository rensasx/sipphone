//! The server of a line.

use rsipstack::sip::Param;
use rsipstack::transport::SipAddr;

use super::LineTable;
use super::params::LineParams;
use super::place::Place;
use crate::error::SipResult;
use crate::sip::transport::way::resolve;

impl LineTable {
    /// The server that requests of the line go to: the one it is registered at, maybe its backup, or,
    /// before it has registered, the one of its settings.
    pub async fn server_in_use(&self, params: &LineParams) -> SipResult<SipAddr> {
        let address = match self.registrar(params.line_id) {
            Some(address) => address,
            None => {
                let usual = Place::usual(&params.hop, params.transport);
                resolve(self.network(), &usual.address()).await?
            }
        };
        let mut server = SipAddr::from(address);
        server.r#type = params.server.params.iter().find_map(|param| match param {
            Param::Transport(transport) => Some(*transport),
            _ => None,
        });
        Ok(server)
    }
}
