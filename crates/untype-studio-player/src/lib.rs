//! Port of `Sources/untype-studio/Model/PlayerController.swift` (untype
//! studio, Swift): the player of a recording and the reader that feeds
//! it. Kept free of GPUI so it can be tested; the app wraps
//! [`PlayerController`] in an entity and follows the protocol described
//! in [`player_controller`].

#![cfg(target_os = "macos")]

pub mod player_controller;
mod qos;

pub use player_controller::{BlockReader, BlockReaderHandle, OnBlock, PlayerController};
