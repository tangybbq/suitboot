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
pub mod error;
pub mod flash;
pub mod hash;
pub mod layout;
mod marks;
mod operations;
mod pages;
pub mod swap;
pub mod table;
#[cfg(test)]
mod test_flash;
pub mod trailer;
mod upgrade;
