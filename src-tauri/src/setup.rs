//! What the user decides in setup: which CLIs are used, and which providers
//! are read. The window names installations by ID and never sends a path.
use mms_domain::ProviderId;
use mms_providers::{Catalog, Found, Selected, Unusable};
use mms_refresh::{Ledger, Refresher};
use mms_storage::{Chosen, Store};
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tauri::State;
use uuid::Uuid;

/// What the host opens outside its window. Tests replace it.
pub struct Outside {
    /// The native file picker. None when the user cancels it.
    pub pick: Box<dyn Fn(ProviderId) -> Option<PathBuf> + Send + Sync>,
    /// Opens an address in the browser and returns whether that worked.
    pub browse: Box<dyn Fn(&str) -> bool + Send + Sync>,
}

pub struct Connections {
    catalog: Arc<Catalog>,
    refresher: Arc<Refresher>,
    ledger: Ledger,
    outside: Outside,
    /// Held while a decision is saved and applied, so that a check that ends
    /// at that moment cannot undo a disconnect.
    /// Remember unsaved disconnects across page changes, too.
    deciding: Mutex<Vec<ProviderId>>,
}

#[derive(Serialize)]
pub struct Decided {
    provider: ProviderId,
    connected: Option<bool>,
}

#[derive(Serialize)]
pub struct SetupState {
    finished: bool,
    connections: Vec<Decided>,
}

/// A decision holds until the app closes, also when it could not be saved.
#[derive(Serialize)]
pub struct Decision {
    saved: bool,
}

impl Connections {
    pub fn new(
        catalog: Arc<Catalog>,
        refresher: Arc<Refresher>,
        ledger: Ledger,
        outside: Outside,
    ) -> Self {
        Self {
            catalog,
            refresher,
            ledger,
            outside,
            deciding: Mutex::default(),
        }
    }

    fn store<T>(&self, work: impl FnOnce(&mut Store) -> mms_storage::Result<T>) -> Option<T> {
        let mut ledger = self.ledger.lock().unwrap_or_else(|e| e.into_inner());
        work(ledger.as_mut().ok()?).ok()
    }

    fn save(&self, work: impl FnOnce(&mut Store) -> mms_storage::Result<()>) -> Decision {
        let saved = self.store(work).is_some();
        Decision { saved }
    }

    /// Continues at launch with what the user decided. Without a store no
    /// provider is read before the user asks.
    pub fn resume(&self) {
        let setup = self.store(|store| store.setup()).unwrap_or_default();
        for decided in setup.connections {
            if let Some(Chosen { path, confirmed }) = decided.chosen {
                let selected = Selected {
                    path: path.into(),
                    confirmed: confirmed.map(Into::into),
                };
                self.catalog.restore(decided.provider, selected);
            }
            if decided.connected == Some(true) {
                drop(self.refresher.switch(decided.provider, true));
            }
        }
    }

    /// A result connects the provider.
    pub fn checked(&self, provider: ProviderId) {
        let mut disconnected = self.deciding.lock().unwrap_or_else(|e| e.into_inner());
        if self.refresher.is_on(provider) {
            disconnected.retain(|id| *id != provider);
            self.save(|store| store.save_connected(provider, true));
        }
    }

    fn disconnect(&self, provider: ProviderId) -> Decision {
        let mut disconnected = self.deciding.lock().unwrap_or_else(|e| e.into_inner());
        let decision = self.save(|store| store.save_connected(provider, false));
        if !decision.saved && !disconnected.contains(&provider) {
            disconnected.push(provider);
        }
        self.refresher.switch(provider, false);
        decision
    }

    fn choose(&self, provider: ProviderId, id: Uuid) -> Result<Decision, Unusable> {
        let _deciding = self.deciding.lock().unwrap_or_else(|e| e.into_inner());
        let Selected { path, confirmed } = self.catalog.select(provider, id)?;
        // What the other CLI said may be about another account.
        self.refresher.switch(provider, false);
        let text = |path: PathBuf| path.into_os_string().into_string();
        let (Ok(path), Ok(confirmed)) = (text(path), confirmed.map(text).transpose()) else {
            return Ok(Decision { saved: false });
        };
        let chosen = Chosen { path, confirmed };
        Ok(self.save(|store| store.save_chosen(provider, &chosen)))
    }
}

type Shared<'a> = State<'a, Arc<Connections>>;

async fn off_main<T: Send + 'static>(
    connections: Shared<'_>,
    work: impl FnOnce(&Connections) -> T + Send + 'static,
) -> Result<T, ()> {
    let connections = connections.inner().clone();
    let done = tauri::async_runtime::spawn_blocking(move || work(&connections)).await;
    done.map_err(|_| ())
}

/// Rejects without a readable store, because then nobody knows what the user
/// disconnected.
#[tauri::command]
pub async fn setup_state(connections: Shared<'_>) -> Result<SetupState, ()> {
    off_main(connections, |c| {
        let disconnected = c.deciding.lock().unwrap_or_else(|e| e.into_inner());
        let setup = c.store(|store| store.setup())?;
        let mut connections: Vec<_> = setup
            .connections
            .into_iter()
            .filter(|d| !disconnected.contains(&d.provider))
            .map(|d| Decided {
                provider: d.provider,
                connected: d.connected,
            })
            .collect();
        connections.extend(disconnected.iter().map(|&provider| Decided {
            provider,
            connected: Some(false),
        }));
        Some(SetupState {
            finished: setup.finished,
            connections,
        })
    })
    .await?
    .ok_or(())
}

/// Also when the user skips it.
#[tauri::command]
pub async fn finish_setup(connections: Shared<'_>) -> Result<Decision, ()> {
    off_main(connections, |c| c.save(|store| store.finish_setup())).await
}

/// Stops reading a provider. The CLI stays signed in, and history stays.
#[tauri::command]
pub async fn disconnect_provider(
    provider: ProviderId,
    connections: Shared<'_>,
) -> Result<Decision, ()> {
    off_main(connections, move |c| c.disconnect(provider)).await
}

/// Runs only `--version`, and only of CLIs that may run.
#[tauri::command]
pub async fn provider_installations(
    provider: ProviderId,
    connections: Shared<'_>,
) -> Result<Vec<Found>, ()> {
    off_main(connections, move |c| {
        c.catalog.discover(provider, &|| false)
    })
    .await
}

/// Uses an installation from the list. For one in an unfamiliar folder this
/// is the user's confirmation of the path that the list shows.
#[tauri::command]
pub async fn choose_installation(
    provider: ProviderId,
    installation: Uuid,
    connections: Shared<'_>,
) -> Result<Decision, Option<Unusable>> {
    let work = move |c: &Connections| c.choose(provider, installation);
    off_main(connections, work)
        .await
        .map_err(|()| None)?
        .map_err(Some)
}

/// Lets the user point to a CLI, which then appears in the list. False when
/// they cancel.
#[tauri::command]
pub async fn locate_installation(
    provider: ProviderId,
    connections: Shared<'_>,
) -> Result<bool, Option<Unusable>> {
    let work = move |c: &Connections| match (c.outside.pick)(provider) {
        Some(path) => c.catalog.locate(provider, &path).map(|()| true),
        None => Ok(false),
    };
    off_main(connections, work)
        .await
        .map_err(|()| None)?
        .map_err(Some)
}

/// The only addresses that the window can open.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallPage {
    Codex,
    ClaudeCode,
    OpenCode,
    Node,
}

impl InstallPage {
    fn address(self) -> &'static str {
        match self {
            Self::Codex => "https://learn.chatgpt.com/docs/codex/cli",
            Self::ClaudeCode => "https://code.claude.com/docs/en/setup",
            Self::OpenCode => "https://opencode.ai/docs/",
            Self::Node => "https://nodejs.org/en/download",
        }
    }
}

/// Rejects with the address when no browser opens.
#[tauri::command]
pub async fn open_install_page(
    page: InstallPage,
    connections: Shared<'_>,
) -> Result<(), &'static str> {
    let address = page.address();
    match off_main(connections, move |c| (c.outside.browse)(address)).await {
        Ok(true) => Ok(()),
        _ => Err(address),
    }
}
