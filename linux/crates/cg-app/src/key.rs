//! `skyplane-desktop key`: API keys in the system keyring.

use crate::Failure;
use cg_providers::api::{Service, verify_key};
use cg_providers::registry::Registry;
use std::io::{IsTerminal, Read};

/// What prints the clipboard.
const PASTE: &str = if cfg!(target_os = "macos") {
    "pbpaste"
} else if cfg!(windows) {
    "powershell -Command Get-Clipboard"
} else {
    "wl-paste"
};

#[derive(clap::Subcommand)]
pub enum Command {
    /// Read a key from standard input, check it with the service, and store it.
    Set { provider: String },
    /// Remove a stored key.
    Delete { provider: String },
}

pub async fn run(registry: &Registry, command: Command) -> Result<(), Failure> {
    match command {
        Command::Set { provider } => {
            let service = service(&provider)?;
            if std::io::stdin().is_terminal() {
                // A key typed here would stay visible, and as an argument it would be in the shell's history.
                return Err(
                    format!("Send the key through a pipe, for example: {PASTE} | skyplane-desktop key set {provider}").into()
                );
            }
            let mut key = String::new();
            std::io::stdin().read_to_string(&mut key)?;
            verify_key(&service, &key, registry.transport.as_ref()).await?;
            registry.keys.save(service.id(), key.trim()).await?;
            println!("Stored the {} API key.", service.name());
        }
        Command::Delete { provider } => {
            let service = service(&provider)?;
            registry.keys.delete(service.id()).await?;
            println!("Removed the {} API key.", service.name());
        }
    }
    Ok(())
}

fn service(id: &str) -> Result<Service, String> {
    Service::HOSTED.into_iter().find(|service| service.id() == id).ok_or_else(|| {
        let ids: Vec<_> = Service::HOSTED.iter().map(Service::id).collect();
        format!("There is no provider called {id} that uses an API key. Known: {}.", ids.join(", "))
    })
}
