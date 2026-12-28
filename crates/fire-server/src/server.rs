// SPDX-License-Identifier: Apache-2.0
//! The listener, and the order in which a request is checked (spec F12, D-F12-3 … D-F12-21).
//!
//! # Loopback only
//!
//! There is one call in this crate that binds a socket, and the address it binds is a constant:
//! `127.0.0.1`. A caller chooses the port and nothing else. That is the whole of the reason no
//! flag, environment variable or settings value can make this server listen on a network: none
//! of them reaches the address.
//!
//! # The order of the checks
//!
//! A request passes them in this order and the first that fails is the answer; a later check
//! never runs for a request an earlier one refused.
//!
//! 1. a connection slot is free
//! 2. the header block arrives inside its size and its deadline, and parses
//! 3. no body is declared — with a `Host`, no `Transfer-Encoding` and no `Content-Length` above
//!    `max_command_bytes` (D-F12-56)
//! 4. `Host` names this server
//! 5. `Origin` and `Sec-Fetch-Site` do not name another page
//! 6. the address carries no credential
//! 7. the token opens this route's door
//! 8. the path exists, answers the method, and was given no query
//! 9. a reader is sent no body; a writing route passes checks 9w to 13w (`writers`) and only
//!    then is its one command handed to the `Host`
//!
//! `Host` and `Origin` come before the token so that a request relayed by a hostile page is
//! refused whatever token it carries; the token comes before the path so that a caller without
//! one cannot learn which paths exist.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use fire_router::keys::{self, RunKey};
use fire_router::{DataRequest, Routed};
use fire_state::{StateDir, StateError};
use fire_types::KeyId;
use fire_types::endpoint::{BodyKind, RefusalReason};
use serde_json::Value;

use crate::account::Account;
use crate::auth::{KeyProof, LAUNCH_TOKENS_PATH, Presented, SESSIONS_PATH, Tokens, present_key};
use crate::data::{DataPlane, NoBody, SocketClient, SocketSession, read_body};
use crate::documents::{ranking, runs};
use crate::error::{ApiError, Reason};
use crate::events::{self, Events};
use crate::guard::{self, Authority};
use crate::host::{Accepted, Ending, Host};
use crate::http::Conn;
use crate::http::request::{Planes, Request, Verb, is_data_plane, read_request};
use crate::http::response::{Response, drain};
use crate::limits::Limits;
use crate::openapi;
use crate::route::{Answer, Body, Method, Routes};
use crate::tail;
use crate::view::{BuildInfo, ReadView};
use crate::writers::{self, Answers, Checked, Params, Writer};

/// The address this server listens on. A constant: see the module's first section.
const LOOPBACK: Ipv4Addr = Ipv4Addr::LOCALHOST;

/// The route a request-log line names when no route matched.
const NO_ROUTE: &str = "-";
/// Whether a server is there. No token (Q-F12-2).
pub(crate) const HEALTH_PATH: &str = "/health";
/// Whether what is set up is served. No token (Q-F12-2).
pub(crate) const READY_PATH: &str = "/ready";
/// Where the admin token's holder asks the server to end in order (`AR-F12-F16-1`).
pub(crate) const SHUTDOWN_PATH: &str = "/fire/v1/shutdown";
/// The attachment to a controller and its writing routes (spec F19, D-F19-7), which take a
/// token's holder only, never a session.
const ATTACHMENT_PATH: &str = "/fire/v1/attachment";
/// The feeds a controller reads only when the attachment gives them (spec F19, D-F19-24,
/// D-F19-46).
const TELEMETRY_PATHS: [&str; 3] = [
    "/fire/v1/metrics",
    "/fire/v1/telemetry",
    "/fire/v1/telemetry/series",
];
/// The page, as the request log names it (D-F12-53).
pub(crate) const PAGE_PATH: &str = "/";
/// A file of the page, as the request log names it.
pub(crate) const ASSET_PATH: &str = "/assets/{name}";

/// What a server is built from.
pub struct ServerConfig {
    /// The state root to serve. It must be initialised; the server creates nothing.
    pub root: PathBuf,
    /// The port on the loopback address. `0` asks the operating system for a free one.
    pub port: u16,
    /// What the running binary is.
    pub build: BuildInfo,
    /// The limits. [`Limits::default`] unless a test needs a shorter deadline.
    pub limits: Limits,
    /// Where one line per request goes, when requests are logged.
    pub log: Option<RequestLog>,
}

/// Receives one summary per request.
pub type RequestLog = Box<dyn Fn(&RequestSummary) + Send + Sync>;

/// What is known about one request once it has been answered.
///
/// Every field is a word this crate chose: the method is one of a fixed list, the route is the
/// path as the route table spells it, and the code and the reason are the error's own. There is
/// no field here that could hold a header, a path as a client sent it, or a query — so a line
/// built from this cannot hold a token (D-F12-13).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequestSummary {
    /// `GET`, `POST`, … or `-` for a method the server does not know or never read.
    pub method: &'static str,
    /// The route that matched, as the table spells it, or `-`.
    pub route: &'static str,
    /// The HTTP status of the answer.
    pub status: u16,
    /// The class of the refusal, when the request was refused.
    pub code: Option<&'static str>,
    /// The reason of the refusal, when it has one.
    pub reason: Option<&'static str>,
}

impl std::fmt::Display for RequestSummary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {} {}", self.method, self.route, self.status)?;
        if let Some(code) = self.code {
            write!(f, " {code}")?;
        }
        if let Some(reason) = self.reason {
            write!(f, " {reason}")?;
        }
        Ok(())
    }
}

/// The port the settings' `listen` value names, if it names the loopback address.
///
/// The value is `<address>:<port>`. Only the port is ever used; the address is read so that it
/// can be **refused** when it is anything but loopback, rather than quietly ignored — a settings
/// file that asks for a network address must not get a server that looks as if it obeyed.
pub fn port_from_settings(listen: &str) -> Result<u16, ApiError> {
    let refused = || ApiError::refused(Reason::NotLoopback);
    let (address, port) = listen.rsplit_once(':').ok_or_else(refused)?;
    if address != "127.0.0.1" && !address.eq_ignore_ascii_case("localhost") {
        return Err(refused());
    }
    port.parse().map_err(|_| refused())
}

/// The extra listener of an attached machine (spec F19, D-F19-22).
mod extra;

/// Everything a connection's thread reads.
struct Shared {
    /// The loopback port: the extra listener's too, unless the attachment names another
    /// (spec F19, D-F19-22).
    port: u16,
    authority: Authority,
    tokens: Tokens,
    routes: Routes,
    view: ReadView,
    limits: Limits,
    events: Events,
    description: Value,
    connections: AtomicUsize,
    streams: AtomicUsize,
    lingering: AtomicUsize,
    /// Connections of the data plane being served, inside `connections` (D-F12-36).
    inference: AtomicUsize,
    stopping: AtomicBool,
    log: Option<RequestLog>,
    /// The model endpoint, when one is mounted. Without it every path is the control plane's.
    data: Option<DataPlane>,
    /// The command that owns the run, when one is mounted: the writing routes' other side
    /// (D-F12-57). Without it the server is M4's.
    host: Option<Arc<dyn Host>>,
    /// The page's files, served with a `Host` (D-F12-53, D-F12-73). Empty: no page.
    page: &'static [crate::page::File],
    /// The key of the proof that this server holds its root's admin token (D-F12-75).
    identity: [u8; 32],
}

/// A server that is bound and not yet serving.
pub struct Server {
    listener: TcpListener,
    port: u16,
    shared: Arc<Shared>,
}

impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Server")
            .field("port", &self.port)
            .finish_non_exhaustive()
    }
}

impl Server {
    /// Reads the admin token and binds the loopback address.
    ///
    /// The token is read first: a server that cannot authenticate a request must not listen for
    /// one. It is read through `fire-state`, which refuses a token file that others can read.
    pub fn bind(config: ServerConfig) -> Result<Self, ApiError> {
        Self::bind_with(config, Routes::milestone_2())
    }

    pub(crate) fn bind_with(config: ServerConfig, routes: Routes) -> Result<Self, ApiError> {
        let initialised = fire_state::inspect(&config.root)?.initialised;
        if !initialised {
            return Err(StateError::NotInitialised { root: config.root }.into());
        }
        let admin = fire_state::token::read(&StateDir::new(&config.root))?;
        let tokens = Tokens::of_root(&admin, &config.limits, &config.root);
        let identity = crate::identity::key_of(admin.expose());
        drop(admin);

        let listener = TcpListener::bind(SocketAddrV4::new(LOOPBACK, config.port)).map_err(
            |error| match error.kind() {
                std::io::ErrorKind::AddrInUse => ApiError::refused(Reason::AddressInUse),
                _ => ApiError::refused(Reason::BindFailed),
            },
        )?;
        Self::assemble(listener, (tokens, identity), config, routes)
    }

    /// Serves on a listener the caller bound, instead of binding one here.
    ///
    /// For a caller that binds with exclusive use of the port, which this crate cannot: it
    /// forbids the system call that takes (spec F10, D-F10-28; `AR-F12-4`). The listener must
    /// be on the loopback address — anything else is refused, exactly as a settings file that
    /// asks for a network address is. `config.port` is not read: the port is the listener's.
    pub fn bind_on(listener: TcpListener, config: ServerConfig) -> Result<Self, ApiError> {
        let on_loopback = listener
            .local_addr()
            .is_ok_and(|address| address.ip() == std::net::IpAddr::V4(LOOPBACK));
        if !on_loopback {
            return Err(ApiError::refused(Reason::NotLoopback));
        }
        let initialised = fire_state::inspect(&config.root)?.initialised;
        if !initialised {
            return Err(StateError::NotInitialised { root: config.root }.into());
        }
        let admin = fire_state::token::read(&StateDir::new(&config.root))?;
        let tokens = Tokens::of_root(&admin, &config.limits, &config.root);
        let identity = crate::identity::key_of(admin.expose());
        drop(admin);
        Self::assemble(listener, (tokens, identity), config, Routes::milestone_2())
    }

    /// Mounts the model endpoint on this server's socket (spec F11, D-F11-4; D-F12-32): from
    /// here on a path under `/v1` is the data plane's, opened by a data-plane key and nothing
    /// else, and handed to the router after this server's own checks.
    #[must_use]
    pub fn with_data_plane(mut self, data: DataPlane) -> Self {
        // Nothing else holds the shared state before the server serves.
        if let Some(shared) = Arc::get_mut(&mut self.shared) {
            shared.view.mount(
                format!("http://127.0.0.1:{}/v1", self.port),
                Arc::clone(&data.engines),
            );
            shared.data = Some(data);
        }
        self
    }

    /// Mounts what the command running the server keeps of its own run (spec F18, D-F18-6):
    /// `/fire/v1/metrics` reads its counters and its newest sample from `live`.
    #[must_use]
    pub fn with_telemetry(mut self, live: Arc<dyn crate::Live>) -> Self {
        // Nothing else holds the shared state before the server serves.
        if let Some(shared) = Arc::get_mut(&mut self.shared) {
            shared.view.mount_telemetry(live);
        }
        self
    }

    /// Mounts the command that owns the run (D-F12-57): from here on the writing routes of
    /// D-F12-63 are served, each handing one command to `host`, and `Status` says what the page
    /// may do. [`crate::NoHost`] mounts nothing, and the server stays M4's (D-F12-73).
    #[must_use]
    pub fn with_host(mut self, host: Arc<dyn Host>) -> Self {
        if !host.writes() {
            return self;
        }
        // Nothing else holds the shared state before the server serves.
        if let Some(shared) = Arc::get_mut(&mut self.shared) {
            let routes = Routes::milestone_5();
            shared.page = crate::page::PAGE;
            shared.description = openapi::describe(&routes, &shared.limits);
            let mut features = features_of(&routes);
            if !shared.page.is_empty() {
                features.push("web".to_owned());
                features.sort_unstable();
            }
            if host.ends() {
                features.push("shutdown".to_owned());
                features.sort_unstable();
            }
            shared.view.mount_host(Arc::clone(&host), features);
            shared.routes = routes;
            shared.host = Some(host);
        }
        self
    }

    fn assemble(
        listener: TcpListener,
        (tokens, identity): (Tokens, [u8; 32]),
        config: ServerConfig,
        routes: Routes,
    ) -> Result<Self, ApiError> {
        let port = listener
            .local_addr()
            .map_err(|_| ApiError::refused(Reason::BindFailed))?
            .port();

        let features = features_of(&routes);
        let description = openapi::describe(&routes, &config.limits);

        Ok(Self {
            listener,
            port,
            shared: Arc::new(Shared {
                port,
                authority: Authority::new(port),
                tokens,
                routes,
                view: ReadView::new(config.root, config.build, features),
                limits: config.limits,
                events: Events::default(),
                description,
                connections: AtomicUsize::new(0),
                streams: AtomicUsize::new(0),
                lingering: AtomicUsize::new(0),
                inference: AtomicUsize::new(0),
                stopping: AtomicBool::new(false),
                log: config.log,
                data: None,
                host: None,
                page: &[],
                identity,
            }),
        })
    }

    /// The port the server is bound to.
    pub const fn port(&self) -> u16 {
        self.port
    }

    /// The address the server is bound to: always the loopback address.
    pub const fn address(&self) -> SocketAddr {
        SocketAddr::V4(SocketAddrV4::new(LOOPBACK, self.port))
    }

    /// Where events are published for the streams of this server.
    pub fn events(&self) -> Events {
        self.shared.events.clone()
    }

    /// Serves on the calling thread until the process ends.
    pub fn run(self) {
        follow_journals(&self.shared);
        extra::watch(&self.shared);
        accept(&self.listener, &self.shared);
    }

    /// Serves on a thread of its own and returns a handle that can stop it.
    pub fn spawn(self) -> std::io::Result<ServerHandle> {
        let Self {
            listener,
            port,
            shared,
        } = self;
        follow_journals(&shared);
        extra::watch(&shared);
        let for_thread = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("fire-server-accept".to_owned())
            .spawn(move || accept(&listener, &for_thread))?;
        Ok(ServerHandle {
            port,
            shared,
            thread: Some(thread),
        })
    }
}

/// The names `Status.api_features` gives for `routes`, with the routes outside the table.
fn features_of(routes: &Routes) -> Vec<String> {
    let mut features: Vec<String> = routes
        .features()
        .into_iter()
        .chain([
            "launch_tokens",
            "sessions",
            "health",
            "ready",
            // Parts of `Status` and of the stream rather than routes (spec F14, D-F14-5).
            "alerts",
            "status_events",
        ])
        .map(str::to_owned)
        .collect();
    features.sort_unstable();
    features
}

/// A server that is serving on its own thread.
pub struct ServerHandle {
    port: u16,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for ServerHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerHandle")
            .field("port", &self.port)
            .finish_non_exhaustive()
    }
}

impl ServerHandle {
    /// The port the server is bound to.
    pub const fn port(&self) -> u16 {
        self.port
    }

    /// The address the server is bound to: always the loopback address.
    pub const fn address(&self) -> SocketAddr {
        SocketAddr::V4(SocketAddrV4::new(LOOPBACK, self.port))
    }

    /// Where events are published for the streams of this server.
    pub fn events(&self) -> Events {
        self.shared.events.clone()
    }

    /// Mints a launch token for the page this process opens itself (`fire serve --open`,
    /// D-F12-76): the process that read the admin token to start the server holds it already, so
    /// no request is made for it.
    pub fn launch_token(&self) -> Result<crate::LaunchToken, ApiError> {
        self.shared
            .tokens
            .mint_launch_as_owner(Instant::now(), self.shared.view.server_id())
    }

    /// Stops accepting, ends every stream and waits for the accepting thread.
    pub fn stop(mut self) {
        self.halt();
    }

    fn halt(&mut self) {
        self.shared.stopping.store(true, Ordering::SeqCst);
        self.shared.events.close();
        // The accepting thread is blocked waiting for a connection; this one, to the server's
        // own loopback port, is what wakes it so that it can see the flag.
        let _ = TcpStream::connect(self.address());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        if self.thread.is_some() {
            self.halt();
        }
    }
}

/// Starts the thread that reads the runs' journals and publishes their events to the stream.
///
/// It reads and never writes, takes no lock, and ends with the server. Where it starts is the
/// end of every journal that is already there, so a stream carries what happens from now on.
/// A thread that could not be started leaves the server serving without run events, which the
/// run's own documents still hold.
fn follow_journals(shared: &Arc<Shared>) {
    // Where the journals end is read here, before the server answers anything, and not on the
    // new thread: a line appended between the two would otherwise be taken for an old one.
    shared.events.follow(shared.view.root());
    // So are the status and the services that a change is told against (D-F12-142). Read on the
    // new thread, which a crowded machine may start late, they could already hold a change made
    // after a stream opened: that change would then never be told.
    let mut documents = catch_unwind(AssertUnwindSafe(|| Documents::now(&shared.view)))
        .unwrap_or(Documents::UNKNOWN);
    let for_thread = Arc::clone(shared);
    let spawned = std::thread::Builder::new()
        .name("fire-server-journals".to_owned())
        .spawn(move || {
            let mut looks: u32 = 0;
            let mut at_journals = Look::default();
            let mut at_documents = Look::default();
            while !for_thread.stopping.load(Ordering::SeqCst) {
                std::thread::sleep(tail::POLL);
                looks = looks.wrapping_add(1);
                let now = Instant::now();
                at_journals.make(now, || for_thread.events.publish_journals());
                if looks.is_multiple_of(DOCUMENT_LOOKS) {
                    at_documents.make(now, || {
                        documents.publish_changes(&for_thread.view, &for_thread.events);
                    });
                }
            }
        });
    drop(spawned);
}

/// How long a look that failed twice in a row waits before it is made again (D-F12-143).
const FAILED_LOOK_PAUSE: Duration = Duration::from_mins(1);

/// One kind of the publisher's looks, and how its last ones went (D-F12-143).
///
/// A look that fails — a `Host` that panics, a reader below it — is that look's failure only:
/// the next one is made as usual, rather than every stream going silent until the server ends.
/// One that fails again at once is paused for [`FAILED_LOOK_PAUSE`], and again after each failure
/// that follows, so that a look that always fails says so once a minute, not four times a second.
#[derive(Debug, Default)]
struct Look {
    failed_in_a_row: u32,
    paused_until: Option<Instant>,
}

impl Look {
    /// Makes the look, unless it is paused at `now`.
    fn make(&mut self, now: Instant, look: impl FnOnce()) {
        if self.paused_until.is_some_and(|until| now < until) {
            return;
        }
        if catch_unwind(AssertUnwindSafe(look)).is_ok() {
            *self = Self::default();
        } else {
            self.failed_in_a_row = self.failed_in_a_row.saturating_add(1);
            if self.failed_in_a_row >= 2 {
                self.paused_until = Some(now + FAILED_LOOK_PAUSE);
            }
        }
    }
}

/// The status and the services are looked at every this many looks at the journals: once a
/// second (`AR-F12-F14-3`).
const DOCUMENT_LOOKS: u32 = 4;

/// The status and the services as they were last told on the stream.
struct Documents {
    status: Option<serde_json::Value>,
    services: Option<serde_json::Value>,
}

impl Documents {
    /// Neither could be read: the first look that reads one tells it.
    const UNKNOWN: Self = Self {
        status: None,
        services: None,
    };

    /// What they are now. Nothing is told for them: a stream that opens reads them itself.
    fn now(view: &ReadView) -> Self {
        Self {
            status: status_value(view),
            services: serde_json::to_value(crate::documents::Services {
                services: crate::documents::offers::services(view),
            })
            .ok(),
        }
    }

    /// Tells the whole status, and the whole services document, each time either says something
    /// new (`AR-F12-F14-3`): what the resource would answer, nothing more.
    fn publish_changes(&mut self, view: &ReadView, events: &Events) {
        let status = status_value(view);
        if status.is_some() && status != self.status {
            if let Some(document) = &status {
                events.publish(crate::events::STATUS, document);
            }
            self.status = status;
        }
        let services = serde_json::to_value(crate::documents::Services {
            services: crate::documents::offers::services(view),
        })
        .ok();
        if services.is_some() && services != self.services {
            if let Some(document) = &services {
                events.publish(crate::events::SERVICES, document);
            }
            self.services = services;
        }
    }
}

/// The status as a value, or `None` when it cannot be read (the root is not there).
fn status_value(view: &ReadView) -> Option<serde_json::Value> {
    crate::documents::status::status(view)
        .ok()
        .and_then(|status| serde_json::to_value(status).ok())
}

/// Refusals for want of a connection slot that may be waiting, at once, for their client to
/// finish sending. Past this, such a refusal is written and the connection closed at once.
const MAX_LINGERING: usize = 8;

/// Accepts connections until the server is told to stop.
fn accept(listener: &TcpListener, shared: &Arc<Shared>) {
    for stream in listener.incoming() {
        if shared.stopping.load(Ordering::SeqCst) {
            break;
        }
        let Ok(stream) = stream else {
            // The system refused to hand over a connection, which it does when it is short of
            // something. A pause keeps this loop from spinning until it is not.
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        let accepted = Instant::now();

        let Some(slot) = Slot::take(shared, connections, shared.limits.max_connections) else {
            refuse_for_want_of_a_slot(stream, shared);
            continue;
        };
        let for_thread = Arc::clone(shared);
        let spawned = std::thread::Builder::new()
            .name("fire-server-connection".to_owned())
            .spawn(move || {
                let _slot = slot;
                serve(stream, &for_thread, accepted);
            });
        // A thread that could not be started drops its closure, and with it the connection and
        // the slot; there is nobody to answer.
        drop(spawned);
    }
}

/// Answers a connection there is no slot for.
///
/// The answer is written from the accepting thread, without reading a byte: a client that opens
/// more connections than the server serves costs it one small write each. What the client has
/// already sent is then read into nothing on a thread of its own, so that the answer arrives
/// instead of a reset — but only while a few such threads exist; past that the connection is
/// simply closed.
fn refuse_for_want_of_a_slot(mut stream: TcpStream, shared: &Arc<Shared>) {
    let refusal = ApiError::refused(Reason::TooManyConnections);
    let response = Response::error(&refusal);
    shared.log(UNREAD, NO_ROUTE, &response, Some(&refusal));
    response.send(&mut stream, &shared.limits);

    if let Some(slot) = Slot::take(shared, lingering, MAX_LINGERING) {
        let for_thread = Arc::clone(shared);
        let spawned = std::thread::Builder::new()
            .name("fire-server-linger".to_owned())
            .spawn(move || {
                let _slot = slot;
                drain(&mut stream, &for_thread.limits);
            });
        drop(spawned);
    }
}

/// The method a request-log line names when the request line was never read.
const UNREAD: &str = "-";

fn connections(shared: &Shared) -> &AtomicUsize {
    &shared.connections
}

fn streams(shared: &Shared) -> &AtomicUsize {
    &shared.streams
}

fn lingering(shared: &Shared) -> &AtomicUsize {
    &shared.lingering
}

fn inference(shared: &Shared) -> &AtomicUsize {
    &shared.inference
}

/// One held slot of a counter with a ceiling. Dropping it gives the slot back.
struct Slot {
    shared: Arc<Shared>,
    counter: fn(&Shared) -> &AtomicUsize,
}

impl Slot {
    fn take(
        shared: &Arc<Shared>,
        counter: fn(&Shared) -> &AtomicUsize,
        ceiling: usize,
    ) -> Option<Self> {
        counter(shared)
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |held| {
                (held < ceiling).then_some(held + 1)
            })
            .ok()?;
        Some(Self {
            shared: Arc::clone(shared),
            counter,
        })
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        (self.counter)(&self.shared).fetch_sub(1, Ordering::SeqCst);
    }
}

/// Serves one connection: one request, one answer.
fn serve(mut stream: TcpStream, shared: &Arc<Shared>, accepted: Instant) {
    let _ = stream.set_nodelay(true);
    // The socket is bound to the loopback address, so a peer from anywhere else cannot exist.
    // Checked all the same: if that ever stopped being true, this is where it would be caught.
    if !stream.peer_addr().is_ok_and(|peer| peer.ip().is_loopback()) {
        return;
    }
    // A failure nobody planned for, in a reader or below it, must not take the server down or
    // leave the client without an answer.
    let outcome = catch_unwind(AssertUnwindSafe(|| answer(&mut stream, shared, accepted)));
    if outcome.is_err() {
        let failure = ApiError::failed();
        let response = Response::error(&failure);
        shared.log(UNREAD, NO_ROUTE, &response, Some(&failure));
        response.send(&mut stream, &shared.limits);
    }
}

fn answer(stream: &mut TcpStream, shared: &Arc<Shared>, accepted: Instant) {
    let planes = Planes {
        data: shared.data.is_some(),
        writers: shared.host.is_some(),
    };
    let request = match read_request(stream, &shared.limits, accepted, planes) {
        Ok(request) => request,
        Err(refusal) if refusal.nothing_was_sent => return,
        Err(refusal) => {
            let error = shared.worded(refusal.error);
            let response = Response::error(&error);
            let method = refusal.verb.map_or(UNREAD, Verb::as_str);
            shared.log(method, NO_ROUTE, &response, Some(&error));
            response.send(stream, &shared.limits);
            // The client may still be sending what was refused.
            drain(stream, &shared.limits);
            return;
        }
    };
    let method = request.verb.as_str();

    // Which plane: the one thing read from the path before the token (D-F12-32).
    if let Some(data) = &shared.data
        && is_data_plane(&request.path)
    {
        return answer_data(stream, &request, shared, data);
    }

    match decide(&request, shared, stream) {
        Decision::Respond {
            route,
            response,
            refusal,
        } => {
            // The line is written before the answer is sent, so that whoever reads the answer
            // can already find the line.
            shared.log(method, route, &response, refusal.as_ref());
            response.send(stream, &shared.limits);
        }
        Decision::End { route, response } => {
            shared.log(method, route, &response, None);
            response.send(stream, &shared.limits);
            // The answer is out before the end begins: whoever asked reads which server ends.
            if let Some(host) = &shared.host {
                host.end();
            }
        }
        Decision::Stream { route } => {
            let Some(_slot) = Slot::take(shared, streams, shared.limits.max_streams) else {
                let refusal = ApiError::refused(Reason::TooManyStreams);
                let response = Response::error(&refusal);
                shared.log(method, route, &response, Some(&refusal));
                response.send(stream, &shared.limits);
                return;
            };
            shared.log_status(method, route, 200);
            events::serve(stream, &shared.limits, &shared.events);
        }
        Decision::Write {
            route,
            writer,
            params,
            by,
        } => {
            let refusal = match write(stream, &request, shared, writer, (params, by)) {
                Ok(response) => {
                    shared.log(method, route, &response, None);
                    response.send(stream, &shared.limits);
                    return;
                }
                Err(Some(refusal)) => refusal,
                // The client went away in the middle of its own body.
                Err(None) => return,
            };
            let response = Response::error(&refusal);
            shared.log(method, route, &response, Some(&refusal));
            response.send(stream, &shared.limits);
            // The client may still be sending a body that was never read.
            drain(stream, &shared.limits);
        }
    }
}

/// A request of a writing route, past check 8: checks 9w to 13w, then the one command to the
/// `Host`, then the answer it accepted with. `Err(None)`: nobody is there to answer.
fn write(
    stream: &mut TcpStream,
    request: &Request,
    shared: &Shared,
    writer: &Writer,
    asked_by: (Params, Option<fire_types::ActedBy>),
) -> Result<Response, Option<ApiError>> {
    let Some(host) = &shared.host else {
        return Err(Some(ApiError::not_found()));
    };
    let command = match writers::check(
        stream,
        request,
        writer,
        asked_by,
        shared.limits.body_deadline,
    ) {
        Checked::Command(command) => command,
        Checked::Refused(refusal) => return Err(Some(refusal)),
        Checked::Gone => return Err(None),
    };
    let accepted = host.command(command).map_err(Some)?;
    if matches!(
        accepted,
        Accepted::Attached(_) | Accepted::Attachment(_) | Accepted::ControllerToken(_)
    ) {
        // The controller token's digest in force from the next request (D-F19-37).
        shared.tokens.controller_digest(true);
    }
    respond(&shared.view, writer.answers, accepted).map_err(Some)
}

/// The answer to a command the `Host` accepted, as the route's table row says it answers.
fn respond(view: &ReadView, answers: Answers, accepted: Accepted) -> Result<Response, ApiError> {
    match (answers, accepted) {
        (Answers::Run, Accepted::Run { run_id, started }) => {
            // The run's record as it is stored now, as `GET /fire/v1/runs/{run_id}` serves it.
            let stored = runs::run(view, run_id)?;
            Ok(Response::stored(
                if started { 202 } else { 200 },
                stored.into_bytes(),
            ))
        }
        (Answers::Operation, Accepted::Operation(operation)) => Ok(Response::json(
            if operation.running() { 202 } else { 200 },
            &operation,
        )),
        (Answers::Brain, Accepted::Brain(selection)) => Ok(Response::json(200, &selection)),
        (Answers::SignedOut, Accepted::SignedOut(signed_out)) => {
            Ok(Response::json(200, &signed_out))
        }
        (Answers::Key, Accepted::Key(key)) => Ok(Response::json(201, &key)),
        (Answers::KeyRow, Accepted::KeyRow(key)) => Ok(Response::json(200, &key)),
        (Answers::Residency, Accepted::Residency(view)) => Ok(Response::json(202, &view)),
        (Answers::Settings, Accepted::Settings) => Ok(Response::json(
            200,
            &crate::documents::dashboard::settings(view)?,
        )),
        (Answers::Update, Accepted::Update(status)) => Ok(Response::json(200, &status)),
        (Answers::Sharing, Accepted::Sharing(status)) => Ok(Response::json(200, &status)),
        (Answers::Attached, Accepted::Attached(attached)) => Ok(Response::json(201, &attached)),
        (Answers::Attachment, Accepted::Attachment(view)) => Ok(Response::json(200, &view)),
        (Answers::ControllerToken, Accepted::ControllerToken(token)) => {
            Ok(Response::json(201, &token))
        }
        // A `Host` that answered a route with another route's document is a bug, not an answer.
        _ => Err(ApiError::failed()),
    }
}

/// Refuses a request of the data plane with this server's own document, as the control plane
/// would, and reads what the client is still sending into nothing.
fn refuse_data(
    stream: &mut dyn Conn,
    shared: &Shared,
    method: &'static str,
    route: &'static str,
    refusal: &ApiError,
    allow: Option<&'static str>,
) {
    let response = Response::error(refusal);
    let response = match allow {
        Some(allowed) => response.allowing(allowed),
        None => response,
    };
    shared.log(method, route, &response, Some(refusal));
    response.send(stream, &shared.limits);
    drain(stream, &shared.limits);
}

/// Refuses a request of the data plane with one of the router's reasons: F11's document, which
/// is this server's with two members added (D-F12-37).
fn refuse_with_reason(
    stream: &mut dyn Conn,
    shared: &Shared,
    data: &DataPlane,
    method: &'static str,
    route: &'static str,
    reason: RefusalReason,
    key_id: Option<KeyId>,
) {
    let mut client = SocketClient::new(stream, shared.limits.write_deadline);
    data.router.refuse(reason, key_id, &mut client);
    if let Some(status) = client.status() {
        shared.log_status(method, route, status);
    }
    client.finish();
    drain(stream, &shared.limits);
}

/// Whether a request is one a program on this machine sends, the only kind that may go without a
/// key (spec F11, `AR-F11-F14-1`): its peer is a loopback address, and it carries no credential
/// and neither an `Origin` nor a `Sec-Fetch-Site` header — a page in a browser always sends one of
/// them. The listener is bound to loopback, so `serve` has already dropped any other peer; the
/// peer is asked again here so that this rule never rests on that alone.
fn from_a_program_here(peer: Option<IpAddr>, request: &Request) -> bool {
    peer.is_some_and(|peer| peer.is_loopback())
        && request.authorization.is_empty()
        && request.origin.is_empty()
        && request.fetch_site.is_empty()
}

/// A request that may go without a key (spec F11, `AR-F11-F14-1`): it is a program's on this
/// machine (`from_a_program_here`), and a person turned the setting on — `config.json`'s
/// `endpoint.keyless_loopback`, off when absent, written only by the settings route. Read at each
/// such request, so the setting applies from the moment it is written.
fn keyless(
    peer: Option<IpAddr>,
    request: &Request,
    shared: &Shared,
) -> Option<crate::auth::KeyProof> {
    if !from_a_program_here(peer, request) {
        return None;
    }
    let config: fire_types::Config = StateDir::new(shared.view.root())
        .read_json(&fire_state::RelPath::new(fire_state::layout::files::CONFIG).ok()?)
        .ok()
        .flatten()?;
    config
        .endpoint
        .keyless_loopback
        .then_some(crate::auth::KeyProof { key_id: None })
}

/// A request of the data plane (D-F12-32 to D-F12-37). Checks 4 to 6 are the control plane's,
/// unchanged; then the key; then the path, the method and the query; then — last, and only for
/// a route that takes one — the body; and then the router.
fn answer_data(stream: &mut dyn Conn, request: &Request, shared: &Arc<Shared>, data: &DataPlane) {
    let method = request.verb.as_str();

    // 4 to 6: `Host`, `Origin` and fetch metadata, no credential in the address.
    if let Err(refusal) = shared
        .authority
        .check_host(request)
        .and_then(|()| shared.authority.check_origin(request))
        .and_then(|()| guard::check_no_credential_in_address(request))
    {
        return refuse_data(stream, shared, method, NO_ROUTE, &refusal, None);
    }

    // 7: the key. A launch token shown here is spent, as it is wherever it is shown; whatever
    // else the control plane's tokens say of this credential is not looked at, because none
    // of them opens this plane. The live keys are read now, so that a revoked key has stopped
    // working and a new one works. A file that cannot be read is no key.
    let _ = shared
        .tokens
        .present(&request.authorization, Instant::now());
    let live = keys::digests(&StateDir::new(shared.view.root())).unwrap_or_default();
    let run = data.run_key.as_ref().map(RunKey::sha256);
    let peer = stream.peer_addr().ok().map(|peer| peer.ip());
    let keyless = keyless(peer, request, shared);
    let Some(proof) = present_key(&request.authorization, &live, run).or(keyless) else {
        // The one answer, byte for byte, whatever was wrong (D-F12-11).
        return refuse_data(
            stream,
            shared,
            method,
            NO_ROUTE,
            &ApiError::unauthorised(),
            None,
        );
    };

    serve_data(stream, request, shared, data, &proof);
}

/// Check 8 on — the path, the method, the query, the body — and the router, for a request of
/// the data plane whose `Host`, origin and key were found good already: by the loopback
/// listener's checks above, or by the extra listener's own (spec F19, D-F19-22).
fn serve_data(
    stream: &mut dyn Conn,
    request: &Request,
    shared: &Arc<Shared>,
    data: &DataPlane,
    proof: &KeyProof,
) {
    let method = request.verb.as_str();

    // 8: the path and the method, by the router's table (spec F11, D-F11-80); then the query.
    // The log writes the table's path — a job's id as `{job_id}` — never the client's.
    let served = match data.router.route_of(method, &request.path) {
        Routed::Served(served) => served,
        Routed::MethodNotAllowed {
            template, allow, ..
        } => {
            let refusal = ApiError::refused(Reason::MethodNotAllowed);
            return refuse_data(stream, shared, method, template, &refusal, Some(allow));
        }
        Routed::NotServed => {
            let reason = RefusalReason::RouteNotServed;
            return refuse_with_reason(
                stream,
                shared,
                data,
                method,
                NO_ROUTE,
                reason,
                proof.key_id,
            );
        }
    };
    let route = served.template;
    // A realtime session: its one query, its opening, then the router (spec F11, D-F11-108).
    if served.route == fire_types::endpoint::Route::Realtime {
        return answer_realtime(stream, request, shared, data, route, proof.key_id);
    }
    if request.query.is_some() {
        let refusal = ApiError::refused(Reason::QueryNotAllowed);
        return refuse_data(stream, shared, method, route, &refusal, None);
    }
    let most = usize::try_from(data.router.limits().max_inference_connections).unwrap_or(0);
    let Some(_slot) = Slot::take(shared, inference, most) else {
        let refusal = ApiError::refused(Reason::TooManyConnections);
        return refuse_data(stream, shared, method, route, &refusal, None);
    };

    // 9 to 11: the body, last.
    let Some(body) = data_body(stream, request, shared, data, &served, proof.key_id) else {
        return;
    };

    let mut client = SocketClient::new(stream, shared.limits.write_deadline);
    data.router.handle(
        &DataRequest {
            route: served.route,
            method: served.method,
            job: served.job.as_deref(),
            content: served.content,
            key_id: proof.key_id,
            content_type: request.content_type.as_deref(),
            accept: request.accept.as_deref(),
            body: &body,
        },
        &mut client,
    );
    if let Some(status) = client.status() {
        shared.log_status(method, route, status);
    }
    client.finish();
    // A job the request made runs on a thread of its own, the router starting none (spec F11,
    // D-F11-104): it ends when its engine has answered, failed, or the job was deleted.
    while let Some(job) = data.router.take_job() {
        let router = Arc::clone(&data.router);
        let _ = std::thread::Builder::new()
            .name("fire-job".to_owned())
            .spawn(move || router.run_job(&job));
    }
}

/// `GET /v1/realtime?model=…` upgraded to a WebSocket (spec F11, D-F11-108; `AR-F12-M6-4`): the
/// query is exactly the model, the headers are an opening of version 13, and the connection is
/// handed to the router, which opens the engine's first.
fn answer_realtime(
    stream: &mut dyn Conn,
    request: &Request,
    shared: &Arc<Shared>,
    data: &DataPlane,
    route: &'static str,
    key_id: Option<KeyId>,
) {
    let method = request.verb.as_str();
    let model = request
        .query
        .as_deref()
        .and_then(|query| query.strip_prefix("model="))
        .filter(|model| {
            !model.is_empty()
                && model
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
        });
    let Some(model) = model else {
        let refusal = ApiError::refused(Reason::QueryNotAllowed);
        return refuse_data(stream, shared, method, route, &refusal, None);
    };
    let Some(key) = request.websocket.key() else {
        let refusal = ApiError::refused(Reason::MalformedRequest);
        return refuse_data(stream, shared, method, route, &refusal, None);
    };
    if request.content_length.is_some_and(|length| length > 0) {
        let refusal = ApiError::refused(Reason::BodyTooLarge);
        return refuse_data(stream, shared, method, route, &refusal, None);
    }
    let most = usize::try_from(data.router.limits().max_inference_connections).unwrap_or(0);
    let Some(_slot) = Slot::take(shared, inference, most) else {
        let refusal = ApiError::refused(Reason::TooManyConnections);
        return refuse_data(stream, shared, method, route, &refusal, None);
    };
    let mut session = SocketSession::new(stream, shared.limits.write_deadline, &request.body_start);
    data.router.realtime(
        &fire_router::RealtimeRequest {
            key_id,
            model,
            key,
            protocols: request.websocket.protocols.as_deref(),
        },
        &mut session,
    );
    if let Some(status) = session.status() {
        shared.log_status(method, route, status);
    }
    session.finish();
}

/// Checks 9 to 11 of a request of the data plane: a length is stated, it is not too large —
/// judged from the header alone, and for a form its type and its boundary first (spec F11,
/// D-F11-81) — and the body arrives in its time. Only then is a byte of it read. `None`: the
/// request was answered, or its client went away.
fn data_body(
    stream: &mut dyn Conn,
    request: &Request,
    shared: &Arc<Shared>,
    data: &DataPlane,
    served: &fire_router::Served,
    key_id: Option<KeyId>,
) -> Option<Vec<u8>> {
    let method = request.verb.as_str();
    let route = served.template;
    let body = match served.body_bytes {
        None if request.content_length.is_some_and(|length| length > 0) => {
            let refusal = ApiError::refused(Reason::BodyTooLarge);
            refuse_data(stream, shared, method, route, &refusal, None);
            return None;
        }
        None => Vec::new(),
        Some(most) => {
            // A form is judged from its header first — its type and its boundary (spec F11,
            // D-F11-81) — and then every body by its stated length, before a byte is read.
            let form = served.body == BodyKind::Multipart;
            let length = form
                .then(|| fire_router::form::boundary(request.content_type.as_deref()))
                .and_then(Result::err)
                .map_or_else(
                    || request.content_length.ok_or(RefusalReason::LengthRequired),
                    Err,
                )
                .and_then(|length| {
                    usize::try_from(length)
                        .ok()
                        .filter(|_| length <= most)
                        .ok_or(RefusalReason::BodyTooLarge)
                });
            let length = match length {
                Ok(length) => length,
                Err(reason) => {
                    refuse_with_reason(stream, shared, data, method, route, reason, key_id);
                    return None;
                }
            };
            let deadline = data.router.limits().body_deadline;
            match read_body(stream, &request.body_start, length, deadline) {
                Ok(body) => body,
                Err(NoBody::Late) => {
                    let refusal = ApiError::refused(Reason::RequestTimeout);
                    refuse_data(stream, shared, method, route, &refusal, None);
                    return None;
                }
                // The client went away in the middle of its own request: nobody to answer.
                Err(NoBody::Short) => return None,
            }
        }
    };
    Some(body)
}

/// What to do with a request that was read.
enum Decision<'a> {
    /// Send this.
    Respond {
        route: &'static str,
        response: Response,
        refusal: Option<ApiError>,
    },
    /// Open the event stream.
    Stream { route: &'static str },
    /// Check the rest of a writing request and hand its command to the `Host`.
    Write {
        route: &'static str,
        writer: &'a Writer,
        params: Params,
        /// Which token holder asked (spec F19, D-F19-40). `None`: a session.
        by: Option<fire_types::ActedBy>,
    },
    /// Send this, then ask the `Host` to end the process (`AR-F12-F16-1`).
    End {
        route: &'static str,
        response: Response,
    },
}

impl Decision<'_> {
    fn refuse(route: &'static str, refusal: ApiError) -> Self {
        Self::Respond {
            route,
            response: Response::error(&refusal),
            refusal: Some(refusal),
        }
    }

    /// What a reader came back with: a computed document is written out, a stored one is sent
    /// as it is.
    fn body(route: &'static str, read: Result<Body, ApiError>) -> Self {
        match read {
            Ok(Body::Document(document)) => Self::document(route, 200, &document),
            Ok(Body::Stored(stored)) => Self::Respond {
                route,
                response: Response::stored(200, stored.into_bytes()),
                refusal: None,
            },
            Ok(Body::Text { media, bytes }) => Self::Respond {
                route,
                response: Response::text(200, media, bytes),
                refusal: None,
            },
            Err(refusal) => Self::refuse(route, refusal),
        }
    }

    fn document(route: &'static str, status: u16, document: &impl serde::Serialize) -> Self {
        Self::Respond {
            route,
            response: Response::json(status, document),
            refusal: None,
        }
    }
}

/// Checks 4 to 9 of the module's list, in that order.
// The checks in their order, one after the other: a list, which reads best whole.
#[allow(clippy::too_many_lines)]
fn decide<'a>(request: &Request, shared: &'a Shared, stream: &TcpStream) -> Decision<'a> {
    if let Err(refusal) = shared
        .authority
        .check_host(request)
        .and_then(|()| shared.authority.check_origin(request))
        .and_then(|()| guard::check_no_credential_in_address(request))
    {
        return Decision::refuse(NO_ROUTE, refusal);
    }

    // The token, before the path is looked at for anything but which door it is. Presenting a
    // launch token spends it, here, wherever it was presented.
    let now = Instant::now();
    let presented = shared.tokens.present(&request.authorization, now);

    // The paths that need no token: `/health`, `/ready` and the page's (D-F12-49, D-F12-53).
    if let Some(answer) = liveness(request, shared).or_else(|| page(request, shared)) {
        return answer;
    }

    match request.path.as_str() {
        LAUNCH_TOKENS_PATH => launching(request, shared, presented, now, stream),
        SHUTDOWN_PATH => ending(request, shared, &presented),
        SESSIONS_PATH => {
            let Presented::Launch(proof) = presented else {
                return Decision::refuse(NO_ROUTE, ApiError::unauthorised());
            };
            if let Err(refusal) = bodiless_post(request) {
                return refuse_method(SESSIONS_PATH, shared.worded(refusal), "POST");
            }
            match shared
                .tokens
                .open_session(proof, Account::peer(stream), now)
            {
                Ok(session) => Decision::document(SESSIONS_PATH, 201, &session),
                Err(refusal) => Decision::refuse(SESSIONS_PATH, refusal),
            }
        }
        path => {
            if !presented.may_read() {
                return Decision::refuse(NO_ROUTE, ApiError::unauthorised());
            }
            let Some(found) = shared.routes.find(path) else {
                return Decision::refuse(NO_ROUTE, ApiError::not_found());
            };
            // What the controller may watch is part of what was agreed (spec F19, D-F19-24).
            if presented == Presented::Controller
                && TELEMETRY_PATHS.contains(&path)
                && !shared.tokens.controller_reads_telemetry()
            {
                return Decision::refuse(NO_ROUTE, ApiError::refused(Reason::TelemetryNotShared));
            }
            let method = match request.verb {
                Verb::Get => Some(Method::Get),
                Verb::Post => Some(Method::Post),
                _ => None,
            };
            let Some(resource) = method.and_then(|method| found.answering(method)) else {
                // The path as the table spells it, for the log: the first resource at it.
                let route = found
                    .answering(Method::Get)
                    .or_else(|| found.answering(Method::Post))
                    .map_or(NO_ROUTE, |resource| resource.path);
                return refuse_method(
                    route,
                    shared.worded(ApiError::refused(Reason::MethodNotAllowed)),
                    found.allow(),
                );
            };
            let route = resource.path;
            let run_id = found.run_id();
            // One resource takes a query, and reads it itself; for every other a query is a
            // refusal.
            if request.query.is_some()
                && !matches!(resource.answer, Answer::Judged | Answer::Queried { .. })
            {
                return Decision::refuse(route, ApiError::refused(Reason::QueryNotAllowed));
            }
            // 9: a reader is sent no body. Without a `Host` check 3 has refused any already.
            if !matches!(resource.answer, Answer::Write(_)) && declares_a_body(request) {
                return Decision::refuse(
                    route,
                    shared.worded(ApiError::refused(Reason::BodyTooLarge)),
                );
            }
            match &resource.answer {
                Answer::Document { read, .. } => Decision::body(route, read(&shared.view)),
                Answer::RunDocument { read, .. } => {
                    // The table gives a run id with every path that has a place for one.
                    let Some(run_id) = run_id else {
                        return Decision::refuse(route, ApiError::failed());
                    };
                    Decision::body(route, read(&shared.view, run_id))
                }
                Answer::ServiceDocument { read, .. } => {
                    let Some(service_id) = found.service_id() else {
                        return Decision::refuse(route, ApiError::failed());
                    };
                    Decision::body(route, read(&shared.view, service_id))
                }
                // Written out through a value, like every computed document, so that it has the
                // layout the commands give theirs.
                Answer::Judged => Decision::body(
                    route,
                    ranking::judged(&shared.view, request.query.as_deref()).and_then(|ranking| {
                        serde_json::to_value(ranking)
                            .map(Body::Document)
                            .map_err(|_| ApiError::failed())
                    }),
                ),
                Answer::Queried { read, .. } => {
                    Decision::body(route, read(&shared.view, request.query.as_deref()))
                }
                Answer::Description => Decision::document(route, 200, &shared.description),
                Answer::Stream => Decision::Stream { route },
                Answer::Write(writer) => {
                    // The attachment's writing routes take a token's holder, never a session:
                    // the one answer of a token the route does not accept (spec F19, D-F19-6).
                    if route.starts_with(ATTACHMENT_PATH) && presented.holder().is_none() {
                        return Decision::refuse(NO_ROUTE, ApiError::unauthorised());
                    }
                    Decision::Write {
                        route,
                        writer,
                        params: found.params.clone(),
                        by: presented.holder(),
                    }
                }
            }
        }
    }
}

/// `POST /fire/v1/launch-tokens`: for the admin token's holder only, with no body; the token
/// names the server it opens a session on (`AR-F12-F16-2`).
fn launching<'a>(
    request: &Request,
    shared: &Shared,
    presented: Presented,
    now: Instant,
    stream: &TcpStream,
) -> Decision<'a> {
    let Presented::Admin(proof) = presented else {
        return Decision::refuse(NO_ROUTE, ApiError::unauthorised());
    };
    if let Err(refusal) = bodiless_post(request) {
        return refuse_method(LAUNCH_TOKENS_PATH, shared.worded(refusal), "POST");
    }
    let Some(account) = Account::requester(stream, shared.view.root()) else {
        return Decision::refuse(NO_ROUTE, ApiError::unauthorised());
    };
    match shared
        .tokens
        .mint_launch(&proof, account, now, shared.view.server_id())
    {
        Ok(launch) => Decision::document(LAUNCH_TOKENS_PATH, 201, &launch),
        Err(refusal) => Decision::refuse(LAUNCH_TOKENS_PATH, refusal),
    }
}

/// `POST /fire/v1/shutdown` (`AR-F12-F16-1`): for the admin token's holder only — a page's
/// session cannot end the server it is talking to — on a server whose `Host` can end it, with
/// no body; answered before the end begins.
fn ending<'a>(request: &Request, shared: &Shared, presented: &Presented) -> Decision<'a> {
    if !matches!(presented, Presented::Admin(_)) {
        return Decision::refuse(NO_ROUTE, ApiError::unauthorised());
    }
    if !shared.host.as_ref().is_some_and(|host| host.ends()) {
        return Decision::refuse(NO_ROUTE, ApiError::not_found());
    }
    if let Err(refusal) = bodiless_post(request) {
        return refuse_method(SHUTDOWN_PATH, shared.worded(refusal), "POST");
    }
    Decision::End {
        route: SHUTDOWN_PATH,
        response: Response::json(
            202,
            &Ending {
                server_id: shared.view.server_id(),
            },
        ),
    }
}

/// A token route answers `POST` with no query and no body.
fn bodiless_post(request: &Request) -> Result<(), ApiError> {
    if request.verb != Verb::Post {
        return Err(ApiError::refused(Reason::MethodNotAllowed));
    }
    if request.query.is_some() {
        return Err(ApiError::refused(Reason::QueryNotAllowed));
    }
    if declares_a_body(request) {
        return Err(ApiError::refused(Reason::BodyTooLarge));
    }
    Ok(())
}

/// Whether a request declares a body of one byte or more. Without a `Host`, check 3 refuses
/// every such request before the token; with one, a body that a route does not take is refused
/// here, after the route (D-F12-56, check 9).
fn declares_a_body(request: &Request) -> bool {
    request.content_length.is_some_and(|length| length > 0)
}

/// A refusal that names the method the path does answer, when the method was the problem.
/// `/health` and `/ready` (Q-F12-2, D-F12-49): the two paths that need no token, because
/// what watches a server has none. Each answers with a status and no body, so that a caller
/// without a token learns that a server is there, or that what is set up is served, and
/// nothing else. They pass the checks every request passes before the token.
fn liveness<'a>(request: &Request, shared: &'a Shared) -> Option<Decision<'a>> {
    let route = match request.path.as_str() {
        HEALTH_PATH => HEALTH_PATH,
        READY_PATH => READY_PATH,
        _ => return None,
    };
    if request.verb != Verb::Get {
        let refusal = ApiError::refused(Reason::MethodNotAllowed);
        return Some(refuse_method(route, refusal, "GET"));
    }
    if request.query.is_some() {
        let refusal = ApiError::refused(Reason::QueryNotAllowed);
        return Some(Decision::refuse(route, refusal));
    }
    if declares_a_body(request) {
        let refusal = shared.worded(ApiError::refused(Reason::BodyTooLarge));
        return Some(Decision::refuse(route, refusal));
    }
    // Ready: every model that is kept loaded is served. With none set up there is nothing
    // to wait for, and the server is as ready as it will be.
    let up = route == HEALTH_PATH
        || shared
            .view
            .models()
            .iter()
            .filter(|model| model.resident)
            .all(|model| model.serving);
    let mut response = Response::empty(if up { 200 } else { 503 });
    // Asked to prove that it is this root's server (D-F12-75): one challenge of its shape, or
    // no proof at all.
    if route == HEALTH_PATH
        && let [challenge] = request.challenges.as_slice()
        && crate::identity::is_a_challenge(challenge)
    {
        let port = shared.authority.port();
        response = response.proving(crate::identity::proof_keyed(
            &shared.identity,
            port,
            challenge,
        ));
    }
    Some(Decision::Respond {
        route,
        response,
        refusal: None,
    })
}

/// `/` and `/assets/<name>` (D-F12-53): a file of the page, which needs no token. They pass the
/// checks every request passes before the token; then `GET` only, no query and no body. A path
/// that is no file of the page is not answered here.
fn page<'a>(request: &Request, shared: &'a Shared) -> Option<Decision<'a>> {
    let file = crate::page::file_of(shared.page, &request.path)?;
    let route = if request.path == PAGE_PATH {
        PAGE_PATH
    } else {
        ASSET_PATH
    };
    if request.verb != Verb::Get {
        let refusal = shared.worded(ApiError::refused(Reason::MethodNotAllowed));
        return Some(refuse_method(route, refusal, "GET"));
    }
    if request.query.is_some() {
        return Some(Decision::refuse(
            route,
            ApiError::refused(Reason::QueryNotAllowed),
        ));
    }
    if declares_a_body(request) {
        let refusal = shared.worded(ApiError::refused(Reason::BodyTooLarge));
        return Some(Decision::refuse(route, refusal));
    }
    Some(Decision::Respond {
        route,
        response: Response::page(file.media_type, file.bytes),
        refusal: None,
    })
}

fn refuse_method(
    route: &'static str,
    refusal: ApiError,
    allowed: &'static str,
) -> Decision<'static> {
    let wrong_method = refusal.reason() == Some(Reason::MethodNotAllowed.code());
    let response = Response::error(&refusal);
    Decision::Respond {
        route,
        response: if wrong_method {
            response.allowing(allowed)
        } else {
            response
        },
        refusal: Some(refusal),
    }
}

impl Shared {
    /// A refusal in the words of this server: two of M4's sentences say that nothing is
    /// written, which is no longer so once a `Host` is mounted. Without one, every sentence is
    /// M4's, byte for byte (D-F12-73).
    fn worded(&self, refusal: ApiError) -> ApiError {
        if self.host.is_none() {
            return refusal;
        }
        if refusal.reason() == Some(Reason::MethodNotAllowed.code()) {
            refusal.with_message("this path does not answer that method")
        } else if refusal.reason() == Some(Reason::BodyTooLarge.code()) {
            refusal.with_message(
                "the request declares a body this path does not take, or one larger than any \
                 path of this server takes",
            )
        } else {
            refusal
        }
    }

    fn log(
        &self,
        method: &'static str,
        route: &'static str,
        response: &Response,
        refusal: Option<&ApiError>,
    ) {
        if let Some(log) = &self.log {
            log(&RequestSummary {
                method,
                route,
                status: response.status(),
                code: refusal.map(|refusal| refusal.class().name()),
                reason: refusal.and_then(ApiError::reason),
            });
        }
    }

    fn log_status(&self, method: &'static str, route: &'static str, status: u16) {
        if let Some(log) = &self.log {
            log(&RequestSummary {
                method,
                route,
                status,
                code: None,
                reason: None,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::route::Reader;
    use std::io::{Read as _, Write as _};

    /// A resource that fails in a way nobody planned for.
    struct Panics;

    impl Reader for Panics {
        type Document = Value;

        fn read(&self, _view: &ReadView) -> Result<Value, ApiError> {
            panic!("a reader failed in a way nobody planned for");
        }
    }

    /// D-F12-143: a look that failed once is made again at once; one that failed twice in a row
    /// is paused for a minute, and again after each failure that follows; a look that works ends
    /// the pause's count.
    #[test]
    fn a_look_that_keeps_failing_is_paused_and_one_that_failed_once_is_not() {
        let start = Instant::now();
        let at = |seconds: u64| start + Duration::from_secs(seconds);
        let mut look = Look::default();
        let mut made = 0_u32;
        let fail = |made: &mut u32| {
            *made += 1;
            panic!("a look that fails");
        };

        look.make(at(0), || fail(&mut made));
        look.make(at(1), || made += 1);
        assert_eq!(made, 2, "a look that failed once is made at the next look");

        look.make(at(2), || fail(&mut made));
        look.make(at(3), || fail(&mut made));
        assert_eq!(made, 4);
        look.make(at(4), || made += 1);
        look.make(at(62), || made += 1);
        assert_eq!(made, 4, "paused for a minute after two failures in a row");
        look.make(at(63), || fail(&mut made));
        look.make(at(64), || made += 1);
        assert_eq!(made, 5, "paused again after the failure that follows");
        look.make(at(123), || made += 1);
        look.make(at(124), || fail(&mut made));
        look.make(at(125), || made += 1);
        assert_eq!(made, 8, "a look that works starts the count again");
    }

    fn ask(port: u16, path: &str, token: &str) -> String {
        let mut stream = TcpStream::connect((LOOPBACK, port)).unwrap();
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\n\r\n"
        )
        .unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        answer
    }

    #[test]
    fn a_reader_that_panics_is_answered_as_failed_and_the_server_keeps_serving() {
        let root = tempfile::tempdir().unwrap();
        fire_state::init(
            root.path(),
            &fire_state::InitOptions {
                scope: fire_types::InstallScope::User,
                version: "0.0.0-test".to_owned(),
                channel: fire_types::Channel::Edge,
            },
        )
        .unwrap();
        let token = fire_state::token::read(&StateDir::new(root.path())).unwrap();
        let routes = Routes::milestone_2().read(
            "/fire/v1/panics",
            "panics",
            "Fails, for the test of what the server does then.",
            Panics,
        );
        let lines: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
        let sink = Arc::clone(&lines);
        let server = Server::bind_with(
            ServerConfig {
                root: root.path().to_path_buf(),
                port: 0,
                build: BuildInfo {
                    version: "0.0.0-test".to_owned(),
                    commit: "unknown".to_owned(),
                    target: "test".to_owned(),
                    profile: "debug".to_owned(),
                    channel: fire_types::Channel::Edge,
                },
                limits: Limits::default(),
                log: Some(Box::new(move |summary| {
                    sink.lock().unwrap().push(summary.to_string());
                })),
            },
            routes,
        )
        .unwrap()
        .spawn()
        .unwrap();
        let port = server.port();

        let failed = ask(port, "/fire/v1/panics", token.expose());
        assert!(failed.starts_with("HTTP/1.1 500 "), "{failed}");
        assert!(failed.contains("\"code\":\"failed\""));
        assert!(failed.contains("\"exit_code\":1"));
        // What went wrong inside is not the caller's to read.
        assert!(!failed.contains("nobody planned for"));

        // The next request, and the one after a second failure, are served.
        assert!(ask(port, "/fire/v1/status", token.expose()).starts_with("HTTP/1.1 200 "));
        assert!(ask(port, "/fire/v1/panics", token.expose()).starts_with("HTTP/1.1 500 "));
        assert!(ask(port, "/fire/v1/status", token.expose()).starts_with("HTTP/1.1 200 "));
        // And the failed connections gave their slots back, once their threads had ended.
        let waited = Instant::now();
        while server.shared.connections.load(Ordering::SeqCst) != 0 {
            assert!(
                waited.elapsed() < Duration::from_secs(5),
                "a slot was never given back"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        server.stop();
        assert!(
            lines
                .lock()
                .unwrap()
                .iter()
                .any(|line| line == "- - 500 failed")
        );
    }

    #[test]
    fn the_settings_give_a_port_and_only_for_the_loopback_address() {
        assert_eq!(port_from_settings("127.0.0.1:3473").unwrap(), 3473);
        assert_eq!(port_from_settings("localhost:4000").unwrap(), 4000);
        assert_eq!(port_from_settings("LocalHost:0").unwrap(), 0);
        for refused in [
            "0.0.0.0:3473",
            "192.168.1.20:3473",
            "[::]:3473",
            "[::1]:3473",
            "example.com:3473",
            "127.0.0.2:3473",
            "127.0.0.1",
            "3473",
            ":3473",
            "127.0.0.1:",
            "127.0.0.1:port",
            "127.0.0.1:70000",
            "",
        ] {
            let error = port_from_settings(refused).unwrap_err();
            assert_eq!(error.reason(), Some("NOT_LOOPBACK"), "{refused:?}");
            assert_eq!(error.class().number(), 46);
        }
    }

    #[test]
    fn a_log_line_is_fixed_words_and_numbers() {
        let line = RequestSummary {
            method: "GET",
            route: "/fire/v1/status",
            status: 403,
            code: Some("forbidden"),
            reason: Some("HOST_NOT_ALLOWED"),
        }
        .to_string();
        assert_eq!(line, "GET /fire/v1/status 403 forbidden HOST_NOT_ALLOWED");
        let plain = RequestSummary {
            method: "GET",
            route: "/fire/v1/status",
            status: 200,
            code: None,
            reason: None,
        }
        .to_string();
        assert_eq!(plain, "GET /fire/v1/status 200");
    }

    /// A data-plane request with the three headers a browser or a client may send.
    fn sent(authorization: &[&str], origin: &[&str], fetch_site: &[&str]) -> Request {
        let owned = |values: &[&str]| values.iter().map(|value| (*value).to_owned()).collect();
        Request {
            verb: Verb::Get,
            path: "/v1/models".to_owned(),
            query: None,
            host: vec!["127.0.0.1:3473".to_owned()],
            origin: owned(origin),
            fetch_site: owned(fetch_site),
            authorization: owned(authorization),
            content_length: None,
            content_type: None,
            media_types: Vec::new(),
            idempotency_keys: Vec::new(),
            challenges: Vec::new(),
            accept: None,
            websocket: crate::http::request::WebSocketOpening::default(),
            body_start: Vec::new(),
        }
    }

    #[test]
    fn only_a_program_on_this_machine_may_go_without_a_key() {
        let bare = sent(&[], &[], &[]);
        for here in [
            IpAddr::from([127, 0, 0, 1]),
            IpAddr::from([127, 0, 0, 2]),
            IpAddr::from(std::net::Ipv6Addr::LOCALHOST),
        ] {
            assert!(from_a_program_here(Some(here), &bare), "{here}");
        }
        // A peer anywhere else, or one that cannot be told: never, whatever it sends.
        for elsewhere in [
            Some(IpAddr::from([192, 168, 1, 5])),
            Some(IpAddr::from([10, 0, 0, 1])),
            Some(IpAddr::from([0, 0, 0, 0])),
            Some(IpAddr::from(std::net::Ipv6Addr::UNSPECIFIED)),
            Some("fe80::1".parse().unwrap()),
            None,
        ] {
            assert!(!from_a_program_here(elsewhere, &bare), "{elsewhere:?}");
        }
        // A page in a browser, or a request that brings a credential, is not let through.
        let here = Some(IpAddr::from([127, 0, 0, 1]));
        for browser in [
            sent(&[], &["http://127.0.0.1:3473"], &[]),
            sent(&[], &["null"], &[]),
            sent(&[], &[], &["none"]),
            sent(&[], &[], &["same-origin"]),
            sent(&["Bearer x"], &[], &[]),
            sent(&[""], &[], &[]),
        ] {
            assert!(!from_a_program_here(here, &browser), "{browser:?}");
        }
    }
}
