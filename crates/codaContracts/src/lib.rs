//! Wire types only. Deserializing a request does not authorize it.
mod generated;
pub mod clientRoutes;
pub use generated::*;

// Missing metadata defaults to None; a present value must be a record, never null.
fn metadata<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Option<KernelRecord>, D::Error> {
    serde::Deserialize::deserialize(de).map(Some)
}
