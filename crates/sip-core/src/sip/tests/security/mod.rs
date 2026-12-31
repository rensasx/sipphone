//! What somebody hostile may try: from the network, through a file that names the settings of a line,
//! or by never answering. Whatever they send, the engine goes on for everybody else.
//!
//! Who may send a request at all is tested in `call/strangers.rs`, the route of a digest in
//! `blf/foreign_route.rs`, forged certificates in `tls_names.rs`, and forged audio beside its code in
//! `media/`.

mod documents;
mod floods;
mod settings;
mod tarpits;
