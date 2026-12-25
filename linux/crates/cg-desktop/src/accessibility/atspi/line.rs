use ::atspi::AtspiError;
use ::atspi::object_ref::ObjectRefOwned;
use ::atspi::proxy::accessible::AccessibleProxy;
use ::atspi::proxy::application::ApplicationProxy;
use ::atspi::zbus::address::transport::{Transport, UnixSocket};
use ::atspi::zbus::fdo::PropertiesProxy;
use ::atspi::zbus::names::{InterfaceName, UniqueName};
use ::atspi::zbus::{Address, Connection, connection};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::net::UnixStream;
use tokio::time::timeout;

const OPEN_LIMIT: Duration = Duration::from_millis(50);

/// How the objects of one application are asked while a window is read: past the bus if the application offers
/// that, since the bus takes longer to pass a question on than most applications take to answer it.
pub struct Line {
    bus: Connection,
    direct: Option<(UniqueName<'static>, Connection)>,
    /// Whether the application tells all properties of an object at once. Qt does not.
    tells_all: AtomicBool,
}

/// What an object says about itself. `None` for what it did not answer.
pub struct Properties {
    pub name: Option<String>,
    pub description: Option<String>,
    pub child_count: Option<i32>,
}

impl Line {
    /// `process` is the one that the object certainly belongs to. Without it the bus is used.
    pub async fn open(bus: &Connection, object: &ObjectRefOwned, process: Option<u32>) -> Self {
        let direct = async {
            let name = object.name()?.clone();
            let connection = connect(bus, &name, process?).await.ok()??;
            Some((name, connection))
        };
        let direct = timeout(OPEN_LIMIT, direct).await.ok().flatten();
        Self { bus: bus.clone(), direct, tells_all: AtomicBool::new(true) }
    }

    /// A window can contain objects of another application, which only the bus reaches.
    pub fn to(&self, object: &ObjectRefOwned) -> &Connection {
        self.direct.as_ref().filter(|(name, _)| object.name() == Some(name)).map_or(&self.bus, |(_, direct)| direct)
    }

    pub async fn properties(&self, proxy: &AccessibleProxy<'_>) -> Properties {
        if self.tells_all.load(Ordering::Relaxed) {
            if let Some(all) = all_properties(proxy).await {
                return all;
            }
            self.tells_all.store(false, Ordering::Relaxed);
        }
        let (name, description, child_count) = tokio::join!(proxy.name(), proxy.description(), proxy.child_count());
        Properties { name: name.ok(), description: description.ok(), child_count: child_count.ok() }
    }
}

async fn all_properties(proxy: &AccessibleProxy<'_>) -> Option<Properties> {
    let object = proxy.inner();
    let properties =
        PropertiesProxy::builder(object.connection()).destination(object.destination()).ok()?.path(object.path()).ok()?;
    let interface = InterfaceName::from_static_str_unchecked("org.a11y.atspi.Accessible");
    let mut all = properties.build().await.ok()?.get_all(interface).await.ok()?;
    Some(Properties {
        name: Some(all.remove("Name")?.try_into().ok()?),
        description: Some(all.remove("Description")?.try_into().ok()?),
        child_count: Some(all.remove("ChildCount")?.try_into().ok()?),
    })
}

/// `None` if there is no such way to it. The application chooses the address, and some kinds of address start a
/// program, so only a socket counts, and only if the same process is behind it.
async fn connect(bus: &Connection, name: &UniqueName<'static>, process: u32) -> Result<Option<Connection>, AtspiError> {
    let application = ApplicationProxy::builder(bus).destination(name.clone())?.build().await?;
    let address: Address = application.get_application_bus_address().await?.parse()?;
    let Transport::Unix(socket) = address.transport() else { return Ok(None) };
    let UnixSocket::File(path) = socket.path() else { return Ok(None) };
    let stream = UnixStream::connect(path).await?;
    if stream.peer_cred()?.pid().and_then(|pid| u32::try_from(pid).ok()) != Some(process) {
        return Ok(None);
    }
    Ok(Some(connection::Builder::unix_stream(stream).p2p().build().await?))
}
