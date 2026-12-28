// SPDX-License-Identifier: Apache-2.0

//! The calls that code makes to the flash, and to the security counter.

use std::cell::RefCell;
use std::rc::Rc;

#[cfg(feature = "rollback-counter")]
use suitboot::counter::SecurityCounter;
use suitboot::flash::{Error, Flash};

/// A call that reads or changes flash. The first number is the device.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Call {
    /// The offset and the length.
    Read(usize, u32, usize),
    /// The offset and the length.
    ReadUnstable(usize, u32, usize),
    /// The offset and the length, and whether it looked erased.
    LooksErased(usize, u32, u32, bool),
    /// The offset and the data.
    Write(usize, u32, Vec<u8>),
    /// The offset and the length.
    Erase(usize, u32, u32),
    /// Reading the security counter of the device.
    ReadCounter,
    /// Raising it to this value.
    RaiseCounter(u64),
    /// Asking for its highest value, which is this. It cannot fail.
    HighestCounter(u64),
}

/// Calls, each with whether it succeeded.
pub type Calls = Vec<(Call, Result<(), Error>)>;

/// Which call fails without reaching the device, counting from zero, and how.
/// Bad ECC does not apply to a change. A check for erased flash does not fail with
/// it either, but finds that the range is not erased.
pub type Fault = Option<(usize, Error)>;

/// A device that records the calls to it.
struct Recorded<'a> {
    flash: &'a mut dyn Flash,
    device: usize,
    log: Rc<RefCell<Calls>>,
    fault: Fault,
}

impl Recorded<'_> {
    /// The error for the next call, if it is the one that fails.
    fn fault(&self, is_read: bool) -> Result<(), Error> {
        match self.fault {
            Some((number, error))
                if number == self.log.borrow().len() && (is_read || error != Error::Ecc) =>
            {
                Err(error)
            }
            _ => Ok(()),
        }
    }

    fn record(&self, call: Call, result: Result<(), Error>) -> Result<(), Error> {
        self.log.borrow_mut().push((call, result));
        result
    }
}

impl Flash for Recorded<'_> {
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
        let result = self.fault(true).and_then(|()| self.flash.read(offset, buf));
        self.record(Call::Read(self.device, offset, buf.len()), result)
    }

    fn read_unstable(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        let result = self
            .fault(true)
            .and_then(|()| self.flash.read_unstable(offset, buf));
        self.record(Call::ReadUnstable(self.device, offset, buf.len()), result)
    }

    fn looks_erased(&self, offset: u32, len: u32) -> Result<bool, Error> {
        let result = match self.fault(true) {
            Err(Error::Ecc) => Ok(false),
            Err(error) => Err(error),
            Ok(()) => self.flash.looks_erased(offset, len),
        };
        let found = result.unwrap_or(false);
        let call = Call::LooksErased(self.device, offset, len, found);
        self.record(call, result.map(|_| ()))?;
        Ok(found)
    }

    fn write(&mut self, offset: u32, data: &[u8]) -> Result<(), Error> {
        let result = self
            .fault(false)
            .and_then(|()| self.flash.write(offset, data));
        self.record(Call::Write(self.device, offset, data.to_vec()), result)
    }

    fn erase(&mut self, offset: u32, len: u32) -> Result<(), Error> {
        let result = self
            .fault(false)
            .and_then(|()| self.flash.erase(offset, len));
        self.record(Call::Erase(self.device, offset, len), result)
    }
}

impl Call {
    /// Whether this changes what is in the flash.
    pub fn is_change(&self) -> bool {
        matches!(self, Call::Write(..) | Call::Erase(..))
    }
}

/// A security counter that records the calls to it, in the same log.
#[cfg(feature = "rollback-counter")]
struct RecordedCounter<'a> {
    counter: &'a mut dyn SecurityCounter,
    log: Rc<RefCell<Calls>>,
}

#[cfg(feature = "rollback-counter")]
impl RecordedCounter<'_> {
    fn record(&self, call: Call, result: Result<(), Error>) {
        self.log.borrow_mut().push((call, result));
    }
}

#[cfg(feature = "rollback-counter")]
impl SecurityCounter for RecordedCounter<'_> {
    fn read(&mut self) -> Result<u64, Error> {
        let result = self.counter.read();
        self.record(Call::ReadCounter, result.map(|_| ()));
        result
    }

    fn raise(&mut self, value: u64) -> Result<(), Error> {
        let result = self.counter.raise(value);
        self.record(Call::RaiseCounter(value), result);
        result
    }

    fn highest(&self) -> u64 {
        let highest = self.counter.highest();
        self.record(Call::HighestCounter(highest), Ok(()));
        highest
    }
}

/// The same as [`record`], for code that also uses the security counter. A fault does not
/// apply to the calls to that, but they count.
#[cfg(feature = "rollback-counter")]
pub fn record_with_counter<R>(
    devices: Vec<&mut dyn Flash>,
    counter: &mut dyn SecurityCounter,
    fault: Fault,
    code: impl FnOnce(&mut [&mut dyn Flash], &mut dyn SecurityCounter) -> R,
) -> (R, Calls) {
    let log = Rc::<RefCell<Calls>>::default();
    let mut counter = RecordedCounter {
        counter,
        log: log.clone(),
    };
    record_in(log, devices, fault, |devices| code(devices, &mut counter))
}

/// Run code on some devices, and give the calls that it made to them.
pub fn record<R>(
    devices: Vec<&mut dyn Flash>,
    fault: Fault,
    code: impl FnOnce(&mut [&mut dyn Flash]) -> R,
) -> (R, Calls) {
    record_in(Rc::default(), devices, fault, code)
}

/// The same, with a log that something else may add to as well.
fn record_in<R>(
    log: Rc<RefCell<Calls>>,
    devices: Vec<&mut dyn Flash>,
    fault: Fault,
    code: impl FnOnce(&mut [&mut dyn Flash]) -> R,
) -> (R, Calls) {
    let mut recorded: Vec<_> = devices
        .into_iter()
        .enumerate()
        .map(|(device, flash)| Recorded {
            flash,
            device,
            log: log.clone(),
            fault,
        })
        .collect();
    let mut devices: Vec<_> = recorded
        .iter_mut()
        .map(|flash| flash as &mut dyn Flash)
        .collect();
    let result = code(&mut devices);
    (result, log.take())
}
