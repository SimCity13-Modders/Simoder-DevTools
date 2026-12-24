//! Legacy region mod → editable Schema 4 source tree migration tests.
//!
//! The synthetic legacy package is built with the real DBPF overlay writer and the real Schema 4
//! encoders (`city_f0_payload`, `f0_pyramid`, `city_state_maps`, `gzip_state`), so the migrator's
//! byte/word round-trips are checked against genuine legacy-shaped entries. An ignored test runs
//! the same flow on the installed shipped 8 km superflat mod.
//!
//! The suite is split by theme under `tests/migrate_schema4/`: shared fixture helpers and CLI
//! wrappers in `common`, synthetic byte parity in `parity`, fail-closed cases in `failure_closed`,
//! the installed-retail anchor check in `retail`, and the two-city flow in `multi_city`.

#[path = "migrate_schema4/common.rs"]
mod common;
#[path = "migrate_schema4/failure_closed.rs"]
mod failure_closed;
#[path = "migrate_schema4/multi_city.rs"]
mod multi_city;
#[path = "migrate_schema4/parity.rs"]
mod parity;
#[path = "migrate_schema4/retail.rs"]
mod retail;
