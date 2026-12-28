// SPDX-License-Identifier: Apache-2.0
//! Ever Fire's local API: the listener on the loopback address, and what protects it (spec F12).
//!
//! The browser view, the desktop shell and Ever One all reach Fire on the machine it runs on
//! through this server. That makes it a **security boundary**, for a reason that is easy to
//! miss: a port on `127.0.0.1` answers to every process on the machine, and to every web page
//! the user has open, because a browser will send a request to `localhost` for any page that
//! asks. So the rule here is the rule of the knowledge-base client: **fail closed, and say why**.
//! Every way a request can be refused has a name, a stable code and a test.
//!
//! # What a request has to pass, in order
//!
//! 1. a connection slot ([`Limits`])
//! 2. the header block inside its size and its deadline
//! 3. no request body — this milestone reads none
//! 4. `Host`: the bound address and port, nothing else
//! 5. `Origin` and `Sec-Fetch-Site`: not another page
//! 6. no credential in the address
//! 7. the token, compared in constant time; one answer for every kind of wrong
//! 8. the path, the method, the query
//!
//! # What this server cannot do
//!
//! In this milestone it cannot change anything, and that is a property of its types rather than
//! of what happens to be registered: a resource is a reader with one method, handed a view of
//! the state root that holds no lock (`route`, [`ReadView`]). It also never listens anywhere
//! but the loopback address — the address is a constant ([`Server::bind`]) — never sends an
//! `Access-Control-*` header, never accepts a token outside the `Authorization` header, and
//! never builds a log line, an error message or an event from something a client sent.
//!
//! # What it serves
//!
//! `status`, `machine`, `kb` and `brain` under `/fire/v1`, each returning the document the
//! matching command prints ([`documents`]); the event stream ([`events`]); and its own
//! description ([`openapi`]). The catalog, runs and run events are served when the crates that
//! define them land: this crate defines none of those types.

#![forbid(unsafe_code)]

mod account;
mod auth;
mod data;
pub mod documents;
mod error;
pub mod events;
mod guard;
pub mod host;
mod http;
pub mod identity;
mod limits;
pub mod openapi;
mod page;
mod route;
mod server;
mod tail;
pub mod tls;
mod view;
pub mod writers;

/// The private parser handed to the fuzz harness (spec F20, D-F20-37); off unless asked for.
#[cfg(feature = "fuzz")]
pub mod fuzz;

pub use auth::{LaunchToken, Session};
pub use data::DataPlane;
pub use documents::{Engines, Live, NoEngines, ServedModel};
pub use error::{ApiError, ErrorBody, ErrorClass, ErrorDocument, Reason};
pub use events::{Events, Hello};
pub use host::{
    Accepted, Command, Ending, Host, NoHost, Offer, Operation, OperationKind, OperationState,
    Reboot, Refusal, Rerun, RerunReason, RunPlan, SetupState, SignInProgress, SignedOut, UndoList,
    UndoableRun, Waiting, Writer,
};
pub use limits::Limits;
pub use route::Stored;
pub use server::{
    RequestLog, RequestSummary, Server, ServerConfig, ServerHandle, port_from_settings,
};
pub use view::{BuildInfo, ReadView};
