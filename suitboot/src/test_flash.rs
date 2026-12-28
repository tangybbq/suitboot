// SPDX-License-Identifier: Apache-2.0

//! A minimal flash device in RAM, for the tests of what is private to this
//! crate, which `sim` also has for the C. Its other tests use a real simulation.

use crate::flash::{Error, Flash};

/// How large the device is.
pub(crate) const SIZE: usize = 1024;

/// A device that panics if it is accessed out of bounds, and counts what
/// changes it.
#[derive(Clone, Debug)]
pub(crate) struct TestFlash {
    pub(crate) data: [u8; SIZE],
    pub(crate) page_size: u32,
    pub(crate) write_size: u32,
    pub(crate) needs_erase: bool,
    pub(crate) changes: u32,
}

impl TestFlash {
    pub(crate) fn new(page_size: u32, write_size: u32) -> Self {
        TestFlash {
            data: [0xff; SIZE],
            page_size,
            write_size,
            needs_erase: true,
            changes: 0,
        }
    }

    /// The same, but it needs no erase.
    pub(crate) fn without_erase(mut self) -> Self {
        self.needs_erase = false;
        self
    }
}

impl Flash for TestFlash {
    fn size(&self) -> u32 {
        SIZE as u32 / self.page_size * self.page_size
    }

    fn erase_size(&self) -> u32 {
        self.page_size
    }

    fn write_size(&self) -> u32 {
        self.write_size
    }

    fn erased_value(&self) -> Option<u8> {
        self.needs_erase.then_some(0xff)
    }

    fn has_ecc(&self) -> bool {
        false
    }

    fn can_read_erased(&self) -> bool {
        true
    }

    fn read(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        self.read_unstable(offset, buf)
    }

    fn read_unstable(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        buf.copy_from_slice(&self.data[offset as usize..][..buf.len()]);
        Ok(())
    }

    fn write(&mut self, offset: u32, data: &[u8]) -> Result<(), Error> {
        self.changes += 1;
        self.data[offset as usize..][..data.len()].copy_from_slice(data);
        Ok(())
    }

    fn erase(&mut self, offset: u32, len: u32) -> Result<(), Error> {
        let range = &mut self.data[offset as usize..][..len as usize];
        if self.needs_erase {
            self.changes += 1;
            range.fill(0xff);
        }
        Ok(())
    }
}
