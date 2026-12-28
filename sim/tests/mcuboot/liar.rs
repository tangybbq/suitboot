// SPDX-License-Identifier: Apache-2.0

//! Flash that gives different data when it is read again.

use std::cell::{Cell, RefCell};

use suitboot::flash::{Error, Flash};
use suitboot::layout::Slot;

/// How the flash behaves.
#[derive(Clone, Copy, Debug)]
pub enum Lie {
    /// The read with this number has these bits inverted, everywhere.
    Once(usize, u8),
    /// Only the read with this number gives other data. Nothing lies once something was
    /// written anywhere, so that no copy is wrong.
    OnlyBeforeWrites(usize),
    /// The same, for all of the reads from this one on.
    FromBeforeWrites(usize),
    /// All of the reads from this one on give other data.
    From(usize),
    /// Each byte is what it should be this many times, and is different after that.
    Times(u32),
    /// The same, but only until something else is written there.
    TimesUntilWritten(u32),
}

/// What a slot can give instead of what it has. All devices share this.
pub struct Liar {
    slot: Slot,
    lie: Lie,
    other: Vec<u8>,
    /// How many reads there were of the part of the slot that `other` is for.
    count: Cell<usize>,
    /// Whether nothing is changed or counted any more.
    is_over: Cell<bool>,
    /// How often each byte was read, or `None` if it was written since.
    times: RefCell<Vec<Option<u32>>>,
}

impl Liar {
    pub fn new(slot: Slot, lie: Lie, other: &[u8]) -> Self {
        Liar {
            slot,
            lie,
            other: other.to_vec(),
            count: Cell::new(0),
            is_over: Cell::new(false),
            times: RefCell::new(vec![Some(0); other.len()]),
        }
    }

    pub fn lie(&self) -> Lie {
        self.lie
    }

    /// How many reads there were of what this can change.
    pub fn reads(&self) -> usize {
        self.count.get()
    }

    /// Run code on devices that this changes.
    pub fn on<R>(
        &self,
        mut devices: Vec<&mut dyn Flash>,
        code: impl FnOnce(&mut [&mut dyn Flash]) -> R,
    ) -> R {
        let mut lying: Vec<_> = (devices.iter_mut().enumerate())
            .map(|(device, flash)| Lying {
                flash: &mut **flash,
                device,
                liar: self,
            })
            .collect();
        let mut devices: Vec<_> = lying.iter_mut().map(|it| it as &mut dyn Flash).collect();
        code(&mut devices)
    }

    /// Which of the bytes in a range of a device this can change.
    fn places(
        &self,
        device: usize,
        offset: u32,
        len: usize,
    ) -> impl Iterator<Item = (usize, usize)> {
        let is_here = device == self.slot.device();
        let (slot, size) = (self.slot.offset(), self.other.len());
        (0..len).filter(move |_| is_here).filter_map(move |index| {
            let at = (offset as usize + index).checked_sub(slot as usize)?;
            (at < size).then_some((index, at))
        })
    }

    fn read(&self, device: usize, offset: u32, buf: &mut [u8]) {
        let places: Vec<_> = self.places(device, offset, buf.len()).collect();
        if places.is_empty() || self.is_over.get() {
            return;
        }
        let number = self.count.replace(self.count.get() + 1);
        let mut times = self.times.borrow_mut();
        for (index, at) in places {
            let written = times[at].is_none();
            let count = times[at].unwrap_or(0);
            if let Some(times) = &mut times[at] {
                *times += 1;
            }
            match self.lie {
                Lie::Once(which, bits) if number == which => buf[index] ^= bits,
                Lie::OnlyBeforeWrites(which) if number == which => {
                    buf[index] = self.other[at];
                }
                Lie::FromBeforeWrites(first) if number >= first => {
                    buf[index] = self.other[at];
                }
                Lie::From(first) if number >= first => buf[index] = self.other[at],
                Lie::Times(most) if count >= most => buf[index] = self.other[at],
                Lie::TimesUntilWritten(most) if count >= most && !written => {
                    buf[index] = self.other[at];
                }
                _ => {}
            }
        }
    }

    fn change(&self, device: usize, offset: u32, len: usize) {
        if matches!(
            self.lie,
            Lie::OnlyBeforeWrites(_) | Lie::FromBeforeWrites(_)
        ) {
            self.is_over.set(true);
        }
        if matches!(self.lie, Lie::TimesUntilWritten(_)) {
            for (_, at) in self.places(device, offset, len) {
                self.times.borrow_mut()[at] = None;
            }
        }
    }
}

struct Lying<'a> {
    flash: &'a mut dyn Flash,
    device: usize,
    liar: &'a Liar,
}

impl Flash for Lying<'_> {
    fn size(&self) -> u32 {
        self.flash.size()
    }

    fn erase_size(&self) -> u32 {
        self.flash.erase_size()
    }

    fn write_size(&self) -> u32 {
        self.flash.write_size()
    }

    fn erased_value(&self) -> Option<u8> {
        self.flash.erased_value()
    }

    fn has_ecc(&self) -> bool {
        self.flash.has_ecc()
    }

    fn can_read_erased(&self) -> bool {
        self.flash.can_read_erased()
    }

    fn read(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        self.flash.read(offset, buf)?;
        self.liar.read(self.device, offset, buf);
        Ok(())
    }

    fn read_unstable(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        self.flash.read_unstable(offset, buf)?;
        self.liar.read(self.device, offset, buf);
        Ok(())
    }

    fn looks_erased(&self, offset: u32, len: u32) -> Result<bool, Error> {
        self.flash.looks_erased(offset, len)
    }

    fn write(&mut self, offset: u32, data: &[u8]) -> Result<(), Error> {
        self.liar.change(self.device, offset, data.len());
        self.flash.write(offset, data)
    }

    fn erase(&mut self, offset: u32, len: u32) -> Result<(), Error> {
        self.liar.change(self.device, offset, len as usize);
        self.flash.erase(offset, len)
    }
}
