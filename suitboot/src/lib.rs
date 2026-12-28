// SPDX-License-Identifier: Apache-2.0

//! The core of the suitboot bootloader.
//!
//! This crate has no dependency on an operating system or an allocator, so
//! that it can be used bare metal as well as from Rust on Zephyr.

#![no_std]

pub mod application;
mod blank;
pub mod boot;
pub mod buffer;
// Without an image format, nothing gives any commands.
#[cfg_attr(
    not(any(
        feature = "front-end-test",
        feature = "front-end-mcuboot",
        feature = "front-end-suit"
    )),
    allow(dead_code)
)]
mod command;
#[cfg(feature = "rollback-counter")]
pub mod counter;
pub mod digest;
pub mod error;
mod executor;
pub mod flash;
#[cfg_attr(
    not(any(
        feature = "front-end-test",
        feature = "front-end-mcuboot",
        feature = "front-end-suit"
    )),
    allow(dead_code)
)]
pub mod front_end;
pub mod hash;
mod image;
pub mod layout;
mod marks;
mod operations;
mod pages;
mod prepare;
mod replace;
mod rollback;
#[cfg(any(feature = "front-end-mcuboot", feature = "front-end-suit"))]
mod signature;
pub mod swap;
pub mod table;
#[cfg(test)]
mod test_flash;
pub mod trailer;
mod upgrade;
