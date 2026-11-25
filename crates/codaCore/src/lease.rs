//! One process-wide workspace authority. Only trusted Rust binds client identities.
#![allow(non_snake_case, non_upper_case_globals)]
use crate::storage::{
    DirectoryId, PathKey, ScopedFiles, StorageError, absolute, components, descend, directoryId,
};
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
    rootKey: PathKey,
    id: WorkspaceId,
    client: Arc<str>,
    label: Arc<str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LeaseOutcome {
    Granted { expiresAt: u64 },
    Held { holderLabel: Option<String> },
    Lost { holderLabel: Option<String> },
}

type WorkspaceId = (DirectoryId, Option<cap_std::time::SystemTime>);

struct LeaseHolder {
    client: Arc<str>,
    label: Arc<str>,
    expires: Instant,
}

#[derive(Default)]
struct Workspace {
    owner: Option<LeaseHolder>,
    revoked: HashSet<Arc<str>>,
}

static workspaces: LazyLock<Mutex<HashMap<WorkspaceId, Workspace>>> =
    LazyLock::new(Default::default);
const lifetime: Duration = Duration::from_secs(90);
const maxLabelBytes: usize = 128;

fn openWorkspaceDir(workspace: &Path) -> Result<(Arc<Dir>, PathKey, WorkspaceId), StorageError> {
    let abs = absolute(workspace)?;
    let canon = std::fs::canonicalize(abs)?;
    let rootKey = PathKey::resolve(&canon)?;
    let dir = Arc::new(Dir::open_ambient_dir(&canon, ambient_authority())?);
    let id = (directoryId(&dir)?, dir.dir_metadata()?.created().ok());
    Ok((dir, rootKey, id))
}

fn nonEmptyLabel(label: &str) -> Option<String> {
    (!label.is_empty()).then(|| label.to_owned())
}

fn assertWriteById(id: &WorkspaceId, client: Option<&str>) -> Result<(), StorageError> {
    let client = client.filter(|c| !c.is_empty());
    let now = Instant::now();
    if let Some(entry) = workspaces.lock().get(id) {
        let heldByOther = entry
            .owner
            .as_ref()
            .is_some_and(|holder| client != Some(holder.client.as_ref()) && holder.expires > now);
        let isRevoked = client.is_some_and(|id| entry.revoked.contains(id));
        if heldByOther || isRevoked {
            return Err(StorageError::Lost);
        }
    }
    Ok(())
}

impl Leases {
    pub fn open(workspace: &Path, trustedClient: &str) -> Result<Self, StorageError> {
        Self::openWithLabel(workspace, trustedClient, "")
    }

    pub fn openWithLabel(
        workspace: &Path,
        trustedClient: &str,
        label: &str,
    ) -> Result<Self, StorageError> {
        if trustedClient.is_empty()
            || label.len() > maxLabelBytes
            || label.bytes().any(|b| b < 0x20 || b == 0x7f)
        {
            return Err(StorageError::Invalid);
        }
        let (dir, rootKey, id) = openWorkspaceDir(workspace)?;
        Ok(Self {
            dir,
            rootKey,
            id,
            client: trustedClient.into(),
            label: label.into(),
        })
    }

    /// Read-only write guard matching desktop lease semantics:
    /// allows writes without a `clientId` when no other client holds an active lease;
    /// rejects writes when another client holds an active lease or this `clientId` was revoked.
    pub fn assertWrite(workspace: &Path, clientId: Option<&str>) -> Result<(), StorageError> {
        let (_, _, id) = openWorkspaceDir(workspace)?;
        assertWriteById(&id, clientId)
    }

    /// Derive the granted subdirectory from this workspace, not from a caller's path or client ID.
    pub fn scope(&self, grantedDirectory: &str) -> Result<ScopedFiles, StorageError> {
        self.scopeInQueue(grantedDirectory, None)
    }

    /// The trusted sidecar passes its current WriteQueue scope for session-file reads and CAS.
    pub fn scopeInQueue(
        &self,
        grantedDirectory: &str,
        scope: Option<&str>,
    ) -> Result<ScopedFiles, StorageError> {
        let parts = components(grantedDirectory)?;
        let dir = descend(&self.dir, &parts)?;
        let rootKey = self.rootKey.joinParts(&parts);
        Ok(ScopedFiles {
            dir: Arc::new(dir),
            rootKey,
            lease: Some(self.clone()),
            sessionQueueScope: scope.map(Arc::from),
        })
    }

    pub fn claim(&self) -> Result<u64, StorageError> {
        match self.claimDetailed(false) {
            LeaseOutcome::Granted { expiresAt } => Ok(expiresAt),
            LeaseOutcome::Held { .. } => Err(StorageError::Held),
            LeaseOutcome::Lost { .. } => Err(StorageError::Lost),
        }
    }

    /// Not a C1 operation. The host must have the owner's explicit confirmation.
    pub fn takeOver(&self) -> Result<u64, StorageError> {
        match self.claimDetailed(true) {
            LeaseOutcome::Granted { expiresAt } => Ok(expiresAt),
            LeaseOutcome::Held { .. } => Err(StorageError::Held),
            LeaseOutcome::Lost { .. } => Err(StorageError::Lost),
        }
    }

    /// Atomically claims or takes over the workspace lease and returns holder label on conflict.
    pub fn claimDetailed(&self, confirmed: bool) -> LeaseOutcome {
        let mut table = workspaces.lock();
        let entry = table.entry(self.id).or_default();
        let now = Instant::now();
        if let Some(holder) = &entry.owner
            && holder.client != self.client
        {
            if holder.expires > now && !confirmed {
                return LeaseOutcome::Held {
                    holderLabel: nonEmptyLabel(&holder.label),
                };
            }
            entry.revoked.insert(holder.client.clone());
        }
        entry.revoked.remove(&self.client);
        entry.owner = Some(LeaseHolder {
            client: self.client.clone(),
            label: self.label.clone(),
            expires: now + lifetime,
        });
        LeaseOutcome::Granted {
            expiresAt: expiresAt(),
        }
    }

    pub fn renew(&self) -> Result<u64, StorageError> {
        match self.renewDetailed() {
            LeaseOutcome::Granted { expiresAt } => Ok(expiresAt),
            LeaseOutcome::Held { .. } => Err(StorageError::Held),
            LeaseOutcome::Lost { .. } => Err(StorageError::Lost),
        }
    }

    /// Atomically renews the lease and returns current holder label if lost.
    pub fn renewDetailed(&self) -> LeaseOutcome {
        let mut table = workspaces.lock();
        let Some(holder) = table.get_mut(&self.id).and_then(|e| e.owner.as_mut()) else {
            return LeaseOutcome::Lost { holderLabel: None };
        };
        if holder.client != self.client {
            return LeaseOutcome::Lost {
                holderLabel: nonEmptyLabel(&holder.label),
            };
        }
        holder.expires = Instant::now() + lifetime;
        LeaseOutcome::Granted {
            expiresAt: expiresAt(),
        }
    }

    pub fn release(&self) {
        let mut table = workspaces.lock();
        if let Some(entry) = table.get_mut(&self.id)
            && entry
                .owner
                .as_ref()
                .is_some_and(|holder| holder.client == self.client)
        {
            entry.owner = None;
            if entry.revoked.is_empty() {
                table.remove(&self.id);
            }
        }
    }

    /// Clears all active workspace leases across the process and returns how many entries were cleared.
    pub fn releaseAll() -> usize {
        let mut table = workspaces.lock();
        let count = table.len();
        table.clear();
        count
    }

    pub(crate) fn allowWrite(&self) -> Result<(), StorageError> {
        assertWriteById(&self.id, Some(&self.client))
    }
}

fn expiresAt() -> u64 {
    (SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        + lifetime)
        .as_millis() as u64
}
