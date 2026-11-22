//! Trusted workspace lease capability (`lease.claim`, `lease.renew`, `lease.release`).
use crate::{
    failure, forbidden,
    service::{fallbackCodeForStatus, sanitizeFailure},
};
use coda_contracts::{HostFailure, HostId, HostLeaseClaimOutput};
use coda_core::{lease::Leases, storage::StorageError};
use serde_json::Value;
use std::sync::{Arc, Mutex as StdMutex};

#[derive(Default)]
pub(crate) struct OwnedLeases {
    leases: Option<Arc<Leases>>,
    revoked: bool,
    claimed: Vec<Arc<Leases>>,
}

impl OwnedLeases {
    pub(crate) fn attach(&mut self, leases: Arc<Leases>) {
        self.leases = Some(leases);
    }
}

fn instanceRevoked() -> HostFailure {
    failure(409, "INSTANCE_REVOKED", "Plugin instance has been unloaded")
}

pub(crate) fn storageFailure(err: StorageError) -> HostFailure {
    let status = i64::from(err.status());
    let rawCode = err.code();
    let code = HostId::try_from(rawCode).unwrap_or_else(|_| fallbackCodeForStatus(status));
    let message = match &err {
        StorageError::Held => "Workspace lease is held by another client",
        StorageError::Lost => "Workspace lease was lost",
        StorageError::Invalid => "Invalid storage request",
        StorageError::Forbidden => "Storage operation forbidden",
        StorageError::Stale => "Storage state is stale",
        StorageError::Busy => "Storage resource is busy",
        StorageError::TooLarge => "Storage payload exceeds limit",
        StorageError::NotFound => "Workspace path not found",
        StorageError::AlreadyExists => "Workspace path already exists",
        StorageError::TooManyLocks => "Too many active file locks",
        StorageError::Io(_) => match rawCode {
            "ENOENT" => "Workspace path not found",
            "EEXIST" => "Workspace path already exists",
            "EACCES" => "Storage operation forbidden",
            "ENOTDIR" => "Path is not a directory",
            "ENOTEMPTY" => "Directory is not empty",
            _ => "Storage operation failed",
        },
    };
    sanitizeFailure(HostFailure {
        status,
        code,
        message: message.into(),
    })
}

fn toOutput(expiresAt: u64) -> Result<Value, HostFailure> {
    let expires_at = i64::try_from(expiresAt)
        .map_err(|_| failure(500, "INTERNAL_ERROR", "Lease expiry overflow"))?;
    serde_json::to_value(HostLeaseClaimOutput { expires_at })
        .map_err(|_| failure(500, "INTERNAL_ERROR", "Failed to serialize lease output"))
}

pub(crate) fn claim(owned: &StdMutex<OwnedLeases>) -> Result<Value, HostFailure> {
    let leases = {
        let guard = owned.lock().unwrap_or_else(|e| e.into_inner());
        if guard.revoked {
            return Err(instanceRevoked());
        }
        guard.leases.clone().ok_or_else(forbidden)?
    };
    let expiresAt = leases.claim().map_err(storageFailure)?;
    let revokedDuringClaim = {
        let mut guard = owned.lock().unwrap_or_else(|e| e.into_inner());
        if guard.revoked {
            true
        } else {
            if !guard.claimed.iter().any(|item| Arc::ptr_eq(item, &leases)) {
                guard.claimed.push(leases.clone());
            }
            false
        }
    };
    if revokedDuringClaim {
        leases.release();
        return Err(instanceRevoked());
    }
    toOutput(expiresAt)
}

pub(crate) fn renew(owned: &StdMutex<OwnedLeases>) -> Result<Value, HostFailure> {
    let leases = {
        let guard = owned.lock().unwrap_or_else(|e| e.into_inner());
        if guard.revoked {
            return Err(instanceRevoked());
        }
        guard.leases.clone().ok_or_else(forbidden)?
    };
    let expiresAt = leases.renew().map_err(storageFailure)?;
    let revokedDuringRenew = owned.lock().unwrap_or_else(|e| e.into_inner()).revoked;
    if revokedDuringRenew {
        leases.release();
        return Err(instanceRevoked());
    }
    toOutput(expiresAt)
}

pub(crate) fn release(owned: &StdMutex<OwnedLeases>) -> Result<Value, HostFailure> {
    let leases = {
        let mut guard = owned.lock().unwrap_or_else(|e| e.into_inner());
        let leases = guard.leases.clone().ok_or_else(forbidden)?;
        guard.claimed.retain(|item| !Arc::ptr_eq(item, &leases));
        leases
    };
    leases.release();
    Ok(Value::Null)
}

pub(crate) fn releaseAll(owned: &StdMutex<OwnedLeases>, markRevoked: bool) {
    let toRelease = {
        let mut guard = owned.lock().unwrap_or_else(|e| e.into_inner());
        if markRevoked {
            guard.revoked = true;
        }
        std::mem::take(&mut guard.claimed)
    };
    for leases in toRelease {
        leases.release();
    }
}
