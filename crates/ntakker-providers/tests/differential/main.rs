//! Differential tests against the Swift sources: the same cases go through
//! `swiftref` (the real Swift factory and providers, `URLSession.shared`
//! redirected to a scripted local server) and through this crate, and the
//! requests on the wire and the results must agree.
//!
//! Nothing here calls a real provider or needs a real key: every request
//! goes to a `TcpListener` on 127.0.0.1.
//!
//! With `SWIFTREF_BIN` set the Swift side runs live and the committed
//! fixtures in `tests/fixtures` must match it (`UPDATE_FIXTURES=1` rewrites
//! them). Without it the fixtures are the Swift side.

mod support;

mod azure_language_hints;
mod factory;
mod http_retry;
mod transcribe;
