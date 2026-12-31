//! The registrations of the SIP lines.

use std::sync::Arc;
use std::time::Duration;

use rsipstack::platform::CancellationToken;
use rsipstack::transaction::endpoint::EndpointInnerRef;
use tokio::sync::mpsc::UnboundedSender;

mod cycle;
mod route;
mod search;
mod seen_address;
mod server_check;
mod task;

use super::line::LineTable;
use super::line::params::LineParams;
use super::transport::our_address::OurAddress;
use super::transport::tls::TlsDialer;
use super::transport::websocket::WebSocketDialer;
use crate::contract::EventSender;
pub(super) use task::LineTask;

/// The registrar has taken a REGISTER of the line, the first one or a refresh. What works for the line
/// hears it from the engine; the registration knows none of them.
pub(super) struct Registered {
    pub params: Arc<LineParams>,
    /// Cancelled when this registration ends. The line may have other settings by the time the news is
    /// read.
    pub stop: CancellationToken,
    /// The server was out of reach before, or is reached another way: what runs on the line has to
    /// tell it our new address.
    pub moved: bool,
}

/// Timing and shutdown settings for one registration task.
#[derive(Clone)]
pub(super) struct LineContext {
    pub endpoint: EndpointInnerRef,
    pub events: EventSender,
    /// The error says why TLS lines cannot work; the same for WSS below.
    pub tls: Result<Arc<TlsDialer>, String>,
    pub websocket: Result<Arc<WebSocketDialer>, String>,
    pub lines: LineTable,
    pub our_address: Arc<OurAddress>,
    pub unregister_timeout: Duration,
    /// How often the server is asked whether it is still there; zero is never.
    pub server_check_interval: Duration,
    /// The line looks after the network itself; otherwise it waits to be told.
    pub watch_network: bool,
    pub news: UnboundedSender<Registered>,
}
