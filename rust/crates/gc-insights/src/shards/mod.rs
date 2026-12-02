//! Shard capture (ports the fork's `feat/shard-capture`, tip 023cf55).
//! Off by default, like the JS (`SC_SHARD_CAPTURE=1` or a switch on the
//! Shards screen turns it on).

pub mod observer;
pub mod signals;
pub mod store;
pub mod tracker;

pub use observer::{ShardsObserver, ShardsShared, SharedShards};
pub use store::ShardStore;
pub use tracker::{ShardEvent, ShardTracker};
