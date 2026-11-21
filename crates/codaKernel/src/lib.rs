//! C3 session storage format. The trusted host owns files, leases and model credentials.
mod schema;
mod session;

pub use session::SessionFile;
