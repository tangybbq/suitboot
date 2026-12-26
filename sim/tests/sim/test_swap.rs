// SPDX-License-Identifier: Apache-2.0

//! A small swap, used ONLY to show that the framework finds real faults.
//!
//! This is not the start of the real swap, and must not become it. It is
//! handed the hash table and the direction, has no state marks, uses the
//! heap, and trusts everything it is given. It follows the sequence and the
//! recovery in `docs/swap.md`, so that a failure of the correct version says
//! something about the design or about the simulated flash.

use std::hash::{DefaultHasher, Hasher};

use sim::Slots;
use suitboot::flash::{Error, Flash};

/// Which way to swap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Install,
    Revert,
}

/// The page hashes of both images, which have the same number of pages.
pub struct Table {
    old: Vec<u64>,
    new: Vec<u64>,
}

impl Table {
    pub fn new(old: &[Vec<u8>], new: &[Vec<u8>]) -> Self {
        assert_eq!(old.len(), new.len());
        let hashes = |pages: &[Vec<u8>]| pages.iter().map(|page| hash(page)).collect();
        Table {
            old: hashes(old),
            new: hashes(new),
        }
    }
}

fn hash(page: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    hasher.write(page);
    hasher.finish()
}

/// Where a page is.
#[derive(Clone, Copy, Debug)]
struct Page {
    device: usize,
    offset: u32,
}

/// The copy of one page to another, as an erase and then writes. The erase
/// does nothing on memory that does not need it.
struct Copy {
    source: Page,
    dest: Page,
    /// The hash of the page that is copied.
    contents: u64,
    /// The hash of what the destination holds before.
    before: u64,
}

/// A swap that is ready to be started or resumed.
pub struct TestSwap {
    page_size: u32,
    copies: Vec<Copy>,
    redo: bool,
}

impl TestSwap {
    pub fn new(direction: Direction, table: &Table, slots: &Slots, page_size: u32) -> Self {
        let page = |slot: suitboot::layout::Slot, index: usize| Page {
            device: slot.device(),
            offset: slot.offset() + index as u32 * page_size,
        };
        let primary = |index| page(slots.primary(), index);
        let upgrade = |index| page(slots.upgrade(), index);
        let (old, new) = (&table.old, &table.new);
        let count = old.len();

        let mut copies = Vec::new();
        match direction {
            Direction::Install => {
                for i in (0..count).rev() {
                    // The page after the new image has the last page of the old
                    // one already.
                    if let Some(&before) = new.get(i + 1) {
                        copies.push(Copy {
                            source: primary(i),
                            dest: upgrade(i + 1),
                            contents: old[i],
                            before,
                        });
                    }
                    copies.push(Copy {
                        source: upgrade(i),
                        dest: primary(i),
                        contents: new[i],
                        before: old[i],
                    });
                }
            }
            Direction::Revert => {
                for i in 0..count {
                    // The first page of the slot still has the first page of
                    // the new image.
                    if i > 0 {
                        copies.push(Copy {
                            source: primary(i),
                            dest: upgrade(i),
                            contents: new[i],
                            before: old[i - 1],
                        });
                    }
                    copies.push(Copy {
                        source: upgrade(i + 1),
                        dest: primary(i),
                        contents: old[i],
                        before: new[i],
                    });
                }
            }
        }
        // There is no way to tell whether these have happened.
        copies.retain(|copy| copy.before != copy.contents);
        TestSwap {
            page_size,
            copies,
            redo: true,
        }
    }

    /// Break the swap, by trusting the last copy that appears to be complete
    /// when recovering.
    pub fn without_redo(mut self) -> Self {
        self.redo = false;
        self
    }

    /// Start the swap, or resume it.
    pub fn run(&self, devices: &mut [&mut dyn Flash]) -> Result<(), Error> {
        let first = self.first(devices)?;
        for copy in &self.copies[first..] {
            self.copy(devices, copy)?;
        }
        Ok(())
    }

    /// Find the first copy to make.
    fn first(&self, devices: &mut [&mut dyn Flash]) -> Result<usize, Error> {
        let mut done = 0;
        for copy in &self.copies {
            if self.hash_at(devices, copy.dest)? != Some(copy.contents) {
                break;
            }
            done += 1;
        }
        if done == 0 || !self.redo {
            return Ok(done);
        }
        // The last one may be only partly complete, unless the one after it
        // had started.
        let next_started = match self.copies.get(done) {
            Some(next) => self.hash_at(devices, next.dest)? != Some(next.before),
            None => false,
        };
        Ok(if next_started { done } else { done - 1 })
    }

    fn copy(&self, devices: &mut [&mut dyn Flash], copy: &Copy) -> Result<(), Error> {
        // Any source may be unstable, and not only the first. Recovery that
        // is itself interrupted can go back by one copy each time, leaving a
        // row of pages that were interrupted but still read correctly.
        let data = self.read(devices, copy.source)?;
        let Some(data) = data.filter(|data| hash(data) == copy.contents) else {
            panic!("the test swap lost its source, {:x?}", copy.source);
        };

        let flash = &mut *devices[copy.dest.device];
        flash.erase(copy.dest.offset, self.page_size)?;
        // Without an erased value there is no such thing as a blank page, and
        // every page has to be written.
        let blank = data.iter().all(|&byte| Some(byte) == flash.erased_value());
        if blank && !flash.has_ecc() {
            return Ok(());
        }
        // Use two writes if possible, so that there is something between them.
        let write_size = flash.write_size();
        let half = (self.page_size / 2).next_multiple_of(write_size);
        for (part, offset) in data
            .chunks(half as usize)
            .zip((copy.dest.offset..).step_by(half as usize))
        {
            flash.write(offset, part)?;
        }
        Ok(())
    }

    /// The hash of a page that may be unstable, or `None` if it cannot be
    /// read.
    fn hash_at(&self, devices: &[&mut dyn Flash], page: Page) -> Result<Option<u64>, Error> {
        Ok(self.read(devices, page)?.map(|data| hash(&data)))
    }

    /// Read a page that may be unstable. The result is `None` if it has bad
    /// ECC.
    fn read(&self, devices: &[&mut dyn Flash], page: Page) -> Result<Option<Vec<u8>>, Error> {
        let mut data = vec![0; self.page_size as usize];
        match devices[page.device].read_unstable(page.offset, &mut data) {
            Ok(()) => Ok(Some(data)),
            Err(Error::Ecc) => Ok(None),
            Err(error) => Err(error),
        }
    }
}
