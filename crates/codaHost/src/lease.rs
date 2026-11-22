//! Trusted workspace lease capability (`lease.claim`, `lease.renew`, `lease.release`).
use crate::{
    failure,
    service::{fallbackCodeForStatus, sanitizeFailure},
};
use coda_contracts::{HostFailure, HostId, HostLeaseClaimOutput};
use coda_core::{lease::Leases, storage::StorageError};
use serde_json::Value;

pub(crate) fn storageFailure(err: StorageError) -> HostFailure {
    let status = i64::from(err.status());
    let code = HostId::try_from(err.code()).unwrap_or_else(|_| fallbackCodeForStatus(status));
    let message = match &err {
        StorageError::Held => "Workspace lease is held by another client",
        StorageError::Lost => "Workspace lease was lost",
        StorageError::Invalid => "Invalid lease request",
        StorageError::Forbidden => "Lease operation forbidden",
        StorageError::Stale => "Workspace lease state is stale",
        StorageError::Busy => "Workspace lease is busy",
        StorageError::TooLarge => "Lease payload exceeds limit",
        StorageError::Io(_) => "Lease operation failed",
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

pub(crate) fn claim(leases: &Leases) -> Result<Value, HostFailure> {
    let expiresAt = leases.claim().map_err(storageFailure)?;
    toOutput(expiresAt)
}

pub(crate) fn renew(leases: &Leases) -> Result<Value, HostFailure> {
    let expiresAt = leases.renew().map_err(storageFailure)?;
    toOutput(expiresAt)
}

pub(crate) fn release(leases: &Leases) -> Value {
    leases.release();
    Value::Null
}
