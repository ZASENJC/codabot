//! One process-wide workspace authority. Only trusted Rust binds client identities.
#![allow(non_snake_case, non_upper_case_globals)]
use crate::storage::{DirectoryId, ScopedFiles, StorageError, absolute, directoryId, subdirectory};
use cap_std::{ambient_authority, fs::Dir};
use parking_lot::Mutex;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{Arc, LazyLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Clone)]
pub struct Leases {
    dir: Arc<Dir>,
    id: WorkspaceId,
    client: Arc<str>,
}

type WorkspaceId = (DirectoryId, Option<cap_std::time::SystemTime>);

#[derive(Default)]
struct Workspace {
    owner: Option<(Arc<str>, Instant)>,
    revoked: HashSet<Arc<str>>,
}

static workspaces: LazyLock<Mutex<HashMap<WorkspaceId, Workspace>>> =
    LazyLock::new(Default::default);
const lifetime: Duration = Duration::from_secs(90);

impl Leases {
    pub fn open(workspace: &Path, trustedClient: &str) -> Result<Self, StorageError> {
        if trustedClient.is_empty() {
            return Err(StorageError::Invalid);
        }
        let dir = Arc::new(Dir::open_ambient_dir(
            absolute(workspace)?,
            ambient_authority(),
        )?);
        Ok(Self {
            id: (directoryId(&dir)?, dir.dir_metadata()?.created().ok()),
            dir,
            client: trustedClient.into(),
        })
    }

    /// Derive the granted subdirectory from this workspace, not from a caller's path or client ID.
    pub fn scope(&self, grantedDirectory: &str) -> Result<ScopedFiles, StorageError> {
        let dir = subdirectory(&self.dir, grantedDirectory)?;
        Ok(ScopedFiles {
            dir: Arc::new(dir),
            lease: self.clone(),
        })
    }

    pub fn claim(&self) -> Result<u64, StorageError> {
        self.acquire(false)
    }

    /// Not a C1 operation. The host must have the owner's explicit confirmation.
    pub fn takeOver(&self) -> Result<u64, StorageError> {
        self.acquire(true)
    }

    fn acquire(&self, confirmed: bool) -> Result<u64, StorageError> {
        let mut table = workspaces.lock();
        let entry = table.entry(self.id).or_default();
        let now = Instant::now();
        if let Some((owner, expires)) = &entry.owner
            && owner != &self.client
        {
            if *expires > now && !confirmed {
                return Err(StorageError::Held);
            }
            entry.revoked.insert(owner.clone());
        }
        entry.revoked.remove(&self.client);
        entry.owner = Some((self.client.clone(), now + lifetime));
        Ok(expiresAt())
    }

    pub fn renew(&self) -> Result<u64, StorageError> {
        let mut table = workspaces.lock();
        let Some((owner, expires)) = table.get_mut(&self.id).and_then(|e| e.owner.as_mut()) else {
            return Err(StorageError::Lost);
        };
        if owner != &self.client {
            return Err(StorageError::Lost);
        }
        *expires = Instant::now() + lifetime;
        Ok(expiresAt())
    }

    pub fn release(&self) {
        let mut table = workspaces.lock();
        if let Some(entry) = table.get_mut(&self.id)
            && entry
                .owner
                .as_ref()
                .is_some_and(|(owner, _)| owner == &self.client)
        {
            entry.owner = None;
            if entry.revoked.is_empty() {
                table.remove(&self.id);
            }
        }
    }

    pub(crate) fn allowWrite(&self) -> Result<(), StorageError> {
        if let Some(entry) = workspaces.lock().get(&self.id)
            && (entry.revoked.contains(&self.client)
                || entry.owner.as_ref().is_some_and(|(owner, expires)| {
                    owner != &self.client && *expires > Instant::now()
                }))
        {
            return Err(StorageError::Lost);
        }
        Ok(())
    }
}

fn expiresAt() -> u64 {
    (SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        + lifetime)
        .as_millis() as u64
}
