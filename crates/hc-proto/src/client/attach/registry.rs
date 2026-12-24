// Derived from herdr-core crates/herdr-core/src/server.rs and viewers.rs (Apache-2.0).

//! [`AttachConn`]: the lazy, single-flight registry a client holds per
//! endpoint — the first open connects, concurrent opens share that one
//! connect (and its one `hello`), a dead connection is rebuilt once by
//! the next open, and the last attach's end closes it all.

use super::conn::Conn;
use super::error::AttachError;
use crate::codec::{Reader, Writer};
use crate::endpoint::{CorePin, Endpoint};
use crate::terminal::AttachParams;
use crate::transport::{Guard, ReadHalf, WriteHalf};
use std::ffi::OsString;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use tokio::sync::OnceCell;

use super::Attach;
use crate::client::lock;

/// A lazily connected shared attach connection for one endpoint: clone it
/// freely, every `attach` rides the same framed connection — one
/// transport, one `hello`, many channels. It connects on the first open
/// (concurrent opens share that one connect), rebuilds once on the first
/// open after the connection dies, and closes when its last attach ends.
/// The local Unix-socket path keeps [`Attach::connect`]; this is for
/// endpoints where the connect itself is expensive, like ssh.
#[derive(Clone)]
pub struct AttachConn {
    inner: Arc<Inner>,
}

struct Inner {
    connect: Connect,
    slot: Mutex<Stage>,
    /// Counts every connection this registry opens.
    stats: Arc<crate::stats::ConnStats>,
}

/// What a shared attach connection holds right now: attach calls waiting
/// for their reply, and the channel table's slots by state.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct AttachGauges {
    /// `terminal.attach` requests sent and not yet answered.
    pub calls_in_flight: usize,
    /// Installed attaches whose frames are routed to them.
    pub channels_live: usize,
    /// Channels whose reply arrived and whose attach is still installing.
    pub channels_held: usize,
    /// Channels closed by this client, waiting for the core's CLOSE.
    pub channels_dead: usize,
}

type PostNegotiate = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

/// Where the shared connection's transport comes from.
enum Connect {
    /// A resolved endpoint — ssh for `Remote`, a socket for `Local`.
    Endpoint {
        endpoint: Endpoint,
        ssh_program: Option<OsString>,
    },
    /// Scripted transports for tests.
    Injected {
        connector: Connector,
        core_pin: Option<CorePin>,
        post_negotiate: Option<PostNegotiate>,
    },
}

/// Single-flight connect state: `Connecting` keeps one `OnceCell` so every
/// concurrent open waits on the same in-flight connect.
enum Stage {
    Empty,
    Connecting(Arc<OnceCell<Arc<Conn>>>),
    Live(Arc<Conn>),
}

/// The halves an injected connector hands the connection.
#[doc(hidden)]
pub struct ConnectParts {
    /// Protocol bytes from the core.
    pub read: ReadHalf,
    /// Protocol bytes to the core.
    pub write: WriteHalf,
    /// The backend's lifetime, when there is one.
    pub guard: Option<Guard>,
}

/// Produces one transport — called again only after a death.
#[doc(hidden)]
pub type Connector = Arc<
    dyn Fn() -> Pin<Box<dyn Future<Output = Result<ConnectParts, AttachError>> + Send>>
        + Send
        + Sync,
>;

impl AttachConn {
    /// A shared attach connection lazily opened on `endpoint`.
    /// `ssh_program` overrides the `ssh` name for tests; production
    /// passes `None`.
    pub fn new(endpoint: Endpoint, ssh_program: Option<OsString>) -> AttachConn {
        AttachConn::with_stats(endpoint, ssh_program, Arc::default())
    }

    /// Like [`new`](Self::new), with every connection's transport counted
    /// into `stats`.
    pub fn with_stats(
        endpoint: Endpoint,
        ssh_program: Option<OsString>,
        stats: Arc<crate::stats::ConnStats>,
    ) -> AttachConn {
        AttachConn {
            inner: Arc::new(Inner {
                connect: Connect::Endpoint {
                    endpoint,
                    ssh_program,
                },
                slot: Mutex::new(Stage::Empty),
                stats,
            }),
        }
    }

    /// The transport counters this connection reports into.
    pub fn stats(&self) -> Arc<crate::stats::ConnStats> {
        Arc::clone(&self.inner.stats)
    }

    /// What the live connection holds right now, for diagnostics.
    pub fn gauges(&self) -> AttachGauges {
        match &*lock(&self.inner.slot) {
            Stage::Live(conn) => conn.gauges(),
            _ => AttachGauges::default(),
        }
    }

    /// A shared attach connection whose transports come from `connect`
    /// instead of an endpoint — tests inject scripted wires this way.
    #[doc(hidden)]
    pub fn with_connector<F, Fut>(connect: F) -> AttachConn
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<ConnectParts, AttachError>> + Send + 'static,
    {
        AttachConn {
            inner: Arc::new(Inner {
                connect: Connect::Injected {
                    connector: Arc::new(move || Box::pin(connect())),
                    core_pin: None,
                    post_negotiate: None,
                },
                slot: Mutex::new(Stage::Empty),
                stats: Arc::default(),
            }),
        }
    }

    /// Like [`with_connector`](Self::with_connector), attaching a [`CorePin`]
    /// and a `post_negotiate` hook invoked after `Conn::negotiate` succeeds
    /// and before `Stage::Live` publication so tests can deterministically
    /// exercise the pre-publication drift gate.
    #[doc(hidden)]
    pub fn with_connector_and_pin<F, Fut, H, HFut>(
        core_pin: CorePin,
        connect: F,
        post_negotiate: H,
    ) -> AttachConn
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<ConnectParts, AttachError>> + Send + 'static,
        H: Fn() -> HFut + Send + Sync + 'static,
        HFut: Future<Output = ()> + Send + 'static,
    {
        AttachConn {
            inner: Arc::new(Inner {
                connect: Connect::Injected {
                    connector: Arc::new(move || Box::pin(connect())),
                    core_pin: Some(core_pin),
                    post_negotiate: Some(Arc::new(move || Box::pin(post_negotiate()))),
                },
                slot: Mutex::new(Stage::Empty),
                stats: Arc::default(),
            }),
        }
    }

    fn core_pin(&self) -> Option<&CorePin> {
        match &self.inner.connect {
            Connect::Endpoint { endpoint, .. } => endpoint.core_pin(),
            Connect::Injected { core_pin, .. } => core_pin.as_ref(),
        }
    }

    /// One attach on the shared connection. The returned `Attach` is the
    /// same handle a dedicated [`Attach::connect`] returns: same API,
    /// same guarantees, only its channel is its own.
    pub async fn attach(&self, params: &AttachParams) -> Result<Attach, AttachError> {
        let conn = self.conn().await?;
        crate::client::check_core_pin_drifted(self.core_pin())?;
        match conn.attach(params).await {
            Err(err) => Err(conn.diagnose(err).await),
            ok => ok,
        }
    }

    /// Test access: entries in the live connection's channel table.
    #[doc(hidden)]
    pub fn channel_map_len(&self) -> usize {
        match &*lock(&self.inner.slot) {
            Stage::Live(conn) => conn.channel_map_len(),
            _ => 0,
        }
    }

    /// Test access: attach calls registered on the live connection.
    #[doc(hidden)]
    pub fn attach_call_count(&self) -> usize {
        match &*lock(&self.inner.slot) {
            Stage::Live(conn) => conn.attach_call_count(),
            _ => 0,
        }
    }

    /// The live shared connection, or one freshly established. The
    /// `OnceCell` makes a burst of opens share a single connect —
    /// including the reconnect many panes trigger after a death.
    async fn conn(&self) -> Result<Arc<Conn>, AttachError> {
        let cell = {
            let mut slot = lock(&self.inner.slot);
            if let Err(err) = crate::client::check_core_pin_drifted(self.core_pin()) {
                if matches!(&*slot, Stage::Live(_)) {
                    *slot = Stage::Empty;
                }
                return Err(AttachError::Open(err));
            }
            match &*slot {
                Stage::Live(conn) if !conn.dead() => return Ok(Arc::clone(conn)),
                Stage::Live(_) | Stage::Empty => {
                    let cell = Arc::new(OnceCell::new());
                    *slot = Stage::Connecting(Arc::clone(&cell));
                    cell
                }
                Stage::Connecting(cell) => Arc::clone(cell),
            }
        };
        match cell.get_or_try_init(|| self.open()).await {
            Ok(conn) => {
                let drifted = {
                    let mut slot = lock(&self.inner.slot);
                    if let Err(err) = crate::client::check_core_pin_drifted(self.core_pin()) {
                        if matches!(&*slot, Stage::Connecting(c) if Arc::ptr_eq(c, &cell)) {
                            *slot = Stage::Empty;
                        }
                        Some(err)
                    } else {
                        if matches!(&*slot, Stage::Connecting(c) if Arc::ptr_eq(c, &cell)) {
                            *slot = Stage::Live(Arc::clone(conn));
                        }
                        None
                    }
                };
                if let Some(err) = drifted {
                    conn.died(None, true);
                    return Err(AttachError::Open(err));
                }
                Ok(Arc::clone(conn))
            }
            Err(err) => {
                let mut slot = lock(&self.inner.slot);
                if matches!(&*slot, Stage::Connecting(c) if Arc::ptr_eq(c, &cell)) {
                    *slot = Stage::Empty;
                }
                Err(err)
            }
        }
    }

    /// One fresh shared connection.
    async fn open(&self) -> Result<Arc<Conn>, AttachError> {
        crate::client::check_core_pin_drifted(self.core_pin())?;
        match &self.inner.connect {
            Connect::Endpoint {
                endpoint,
                ssh_program,
            } => Conn::connect(endpoint, ssh_program.as_deref(), &self.inner.stats).await,
            Connect::Injected {
                connector,
                core_pin,
                post_negotiate,
            } => {
                let parts = connector().await?;
                let conn = Conn::negotiate(
                    Reader::new(parts.read),
                    Writer::new(parts.write),
                    parts.guard,
                    core_pin.as_ref(),
                )
                .await?;
                if let Some(hook) = post_negotiate {
                    hook().await;
                }
                Ok(conn)
            }
        }
    }
}
