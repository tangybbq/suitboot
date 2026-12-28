// SPDX-License-Identifier: Apache-2.0

//! An application that does several upgrades in a row, and what is allowed at each
//! step.
//!
//! What is wrong is the same as in `model/swap_model.py`: a confirmed image is
//! reverted, a reverted one comes back, a request is ignored, an image is
//! reverted without being tried, or the primary slot has anything broken or
//! unstable when its image would be started.
//!
//! To know which of these applies, a [`Record`] follows along outside the
//! flash. It has every state that the upgrade can be in, as a loss leaves more
//! than one.
//!
//! The tests of every image format share this, so it only knows what an image has in
//! flash, and where it starts.

use std::cell::RefCell;

use sim::{Config, Image, Implementation, Machine, RustCode, Scenario, TrustAnchor};
use suitboot::flash::Error;
use suitboot::hash::Hasher;

/// What becomes of a new image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// It is confirmed.
    Kept,
    /// It is not confirmed, so it has to be reverted.
    Reverted,
    /// It is not confirmed, but the old image cannot be put back. That is only so if its
    /// metadata does not say how to install it.
    #[cfg_attr(not(feature = "front-end-suit"), allow(dead_code))]
    Stays,
}

/// An upgrade to do.
#[derive(Clone, Copy, Debug)]
pub struct Step {
    /// The new image, as a position in [`Lifetime::images`].
    pub image: usize,
    pub end: End,
}

/// What an upgrade has got to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Nothing was asked for.
    Idle,
    /// A request was interrupted, so it may count or not, and that can still
    /// change.
    Unsure,
    /// The next boot has to install the new image.
    Requested,
    /// The next boot has to put the old image back.
    Testing,
    Confirmed,
    Reverted,
    /// The request was given up, as the swap could not be prepared. Nothing
    /// changed.
    Refused,
}

impl State {
    /// Whether nothing is left to do.
    fn is_over(self) -> bool {
        matches!(self, State::Confirmed | State::Reverted | State::Refused)
    }

    /// What this can be after a boot that completed, and whether the new image
    /// is then in the primary slot. `changed` is whether the boot wrote
    /// anything, and `end` is what should become of the image.
    fn after_boot(self, changed: bool, end: End) -> (State, bool) {
        match self {
            State::Unsure if !changed => (State::Unsure, false),
            State::Unsure | State::Requested => (State::Testing, true),
            // The upgrade is then over, as if it had been confirmed.
            State::Testing if end == End::Stays => (State::Confirmed, true),
            State::Testing | State::Reverted => (State::Reverted, false),
            State::Idle => (State::Idle, false),
            State::Confirmed => (State::Confirmed, true),
            State::Refused => (State::Refused, false),
        }
    }

    /// What this can be after a loss in the bootloader. `installed` is whether
    /// the new image was all there, and stable. If it was not, the test boot
    /// had not been recorded.
    fn after_lost_boot(self, installed: bool) -> Vec<State> {
        let mut states = vec![self];
        if self == State::Unsure {
            states.push(State::Requested);
        }
        if installed && matches!(self, State::Unsure | State::Requested) {
            states.push(State::Testing);
        }
        states
    }

    /// What this can be after a loss while confirming. The mark that is
    /// replaced can be lost, and then the image is tested again.
    fn after_lost_confirm(self) -> Vec<State> {
        match self {
            State::Testing => vec![State::Testing, State::Requested, State::Confirmed],
            _ => vec![self],
        }
    }
}

/// What is known about an upgrade without looking at the marks.
pub struct Record {
    /// Which step is being done.
    step: usize,
    states: Vec<State>,
    /// What should become of the new image.
    end: End,
    /// How often a device had run out of rewrites when this was requested.
    exhausted: u32,
    /// Whether the last upgrade was found to be over, and no other was started.
    ended: bool,
    old: Image,
    new: Image,
}

impl Record {
    /// Before a step, with this image in the primary slot.
    fn new(step: usize, old: Image) -> Self {
        Record {
            step,
            states: vec![State::Idle],
            end: End::Kept,
            exhausted: 0,
            ended: false,
            new: old.clone(),
            old,
        }
    }

    fn update(&mut self, change: impl Fn(State) -> Vec<State>) {
        let mut states = Vec::new();
        for state in self.states.iter().flat_map(|&state| change(state)) {
            if !states.contains(&state) {
                states.push(state);
            }
        }
        self.states = states;
    }

    /// Let whatever is unstable read differently, the first time that an upgrade is
    /// found to be over. What cleaning up after it interrupts is still held, as in
    /// `docs/swap.md` and the model.
    fn end(&mut self, machine: &Machine) {
        if !self.ended {
            self.ended = true;
            machine.board().upgrade_finished();
        }
    }

    fn all(&self, condition: impl Fn(State) -> bool) -> bool {
        self.states.iter().all(|&state| condition(state))
    }

    /// Only keep the states that agree with what a boot did. `has_old` and `has_new` are
    /// whether the primary slot has these images.
    fn boot(&mut self, has_old: bool, has_new: bool, changed: bool) {
        let before = self.states.clone();
        let end = self.end;
        self.update(|state| {
            let (after, is_new) = state.after_boot(changed, end);
            let is_expected = if is_new { has_new } else { has_old };
            Vec::from_iter(is_expected.then_some(after))
        });
        assert!(
            !self.states.is_empty(),
            "wrong image after {before:?}: {}",
            if has_new {
                "the new one"
            } else if has_old {
                "the old one"
            } else {
                "it is broken"
            }
        );
    }
}

/// A sequence of upgrades on one configuration.
pub struct Lifetime {
    /// What would be needed to create this again.
    pub name: String,
    pub code: &'static dyn Implementation,
    pub config: Config,
    /// Where the trailer starts in the upgrade slot.
    pub trailer: u32,
    /// The size of the buffer.
    pub buffer: usize,
    /// The first one is there at first.
    pub images: Vec<Image>,
    /// What makes the bootloader accept them.
    pub anchors: Vec<TrustAnchor>,
    pub steps: Vec<Step>,
    /// Whether no read has to go past the end of an image.
    pub has_limits: bool,
    /// Whether to also check that what is not allowed is refused.
    pub probe: bool,
    /// The security counter of each of the images.
    #[cfg(feature = "rollback-counter")]
    pub counters: Vec<u64>,
    pub record: RefCell<Option<Record>>,
}

impl Lifetime {
    /// Whether the primary slot has this image.
    fn has(&self, machine: &Machine, image: &Image) -> bool {
        let slot = self.config.slots().primary();
        machine.check_image(slot, 0, image).is_ok()
    }

    pub fn scenario(&self) -> Scenario<'_> {
        Scenario::new(
            format!(
                "{} {}, buffer {}, probe {}",
                self.code.name(),
                self.name,
                self.buffer,
                self.probe
            ),
            &self.config,
            |machine| {
                let slot = self.config.slots().primary();
                machine.load(slot, 0, &self.images[0]);
                self.record
                    .replace(Some(Record::new(0, self.images[0].clone())));
            },
            |machine| {
                let mut record = self.record.borrow_mut();
                self.run(machine, record.as_mut().unwrap())
            },
            |_| Ok(()),
        )
        .with_unstable_trailer(self.trailer)
    }

    /// Boot, and run the application, until every step is done.
    fn run(&self, machine: &mut Machine, record: &mut Record) -> Result<(), Error> {
        for _ in 0..4 * self.steps.len() + 8 {
            self.boot(machine, record)?;
            if !self.application(machine, record)? {
                // There is nothing left to do, so this must not do anything.
                let points = machine.board().points();
                self.boot(machine, record)?;
                assert_eq!(machine.board().points(), points, "an idle boot wrote");
                return Ok(());
            }
        }
        panic!("the upgrades never finished");
    }

    fn boot(&self, machine: &mut Machine, record: &mut Record) -> Result<(), Error> {
        check_marks(machine, self.buffer);
        let slots = self.config.slots();
        let points = machine.board().points();
        let buffer = &mut vec![0; self.buffer];
        #[cfg(feature = "rollback-counter")]
        let was_over = {
            self.look_for_confirmation(machine, record);
            record.all(|state| state == State::Idle || state.is_over())
        };
        let result = machine.boot(self.code, &self.anchors, buffer);
        let has_new = self.has(machine, &record.new);
        let stable = machine.check_stable_in(slots.primary(), 0..slots.primary().size());
        // This is the only reason to give up a request here. The application then
        // has to be able to clean up, and ask again.
        if machine.exhausted() > record.exhausted {
            record.update(|state| match state {
                State::Unsure | State::Requested => vec![state, State::Refused],
                _ => vec![state],
            });
        }
        if result == Err(Error::PowerLoss) {
            let installed = stable.is_ok() && has_new;
            record.update(|state| state.after_lost_boot(installed));
            #[cfg(feature = "rollback-counter")]
            self.check_needed(machine, record);
            return Err(Error::PowerLoss);
        }
        let start = result?;
        assert_eq!(start.counter_error(), None);
        machine.check_start(&start, &self.images).unwrap();
        stable.unwrap();
        let has_old = self.has(machine, &record.old);
        record.boot(has_old, has_new, machine.board().points() != points);
        #[cfg(feature = "rollback-counter")]
        {
            self.check_needed(machine, record);
            let running = self.counter(if has_new { &record.new } else { &record.old });
            let value = machine.counter().sim().inspect();
            assert!(value <= running, "{value} is above the image that runs");
            if was_over {
                assert_eq!(value, running, "the counter was not raised");
            }
        }
        if record.all(State::is_over) {
            record.end(machine);
        }
        Ok(())
    }

    /// The security counter of an image.
    #[cfg(feature = "rollback-counter")]
    fn counter(&self, image: &Image) -> u64 {
        let is_it = |other: &Image| other.data() == image.data();
        let index = self.images.iter().position(is_it).unwrap();
        self.counters[index]
    }

    /// After a loss while confirming, look at the marks to find out whether that counts. If
    /// they are stable, the new image has to stay, even if a later loss damages them.
    #[cfg(feature = "rollback-counter")]
    fn look_for_confirmation(&self, machine: &Machine, record: &mut Record) {
        let has_new = self.has(machine, &record.new);
        if has_new && record.states.contains(&State::Confirmed) && is_surely_over(machine) {
            record.states = vec![State::Confirmed];
        }
    }

    /// Check that the counter of the device still allows every image that may have to run,
    /// even while a loss leaves it open which one that is.
    #[cfg(feature = "rollback-counter")]
    fn check_needed(&self, machine: &Machine, record: &mut Record) {
        self.look_for_confirmation(machine, record);
        let value = machine.counter().sim().inspect();
        let needed = if record.all(|state| state == State::Confirmed) {
            &record.new
        } else {
            // It runs now, or a revert may still need it.
            &record.old
        };
        let needed = self.counter(needed);
        let states = &record.states;
        assert!(value <= needed, "{value} is above {needed}: {states:?}");
    }

    /// Do what the image that is running would do next. The result is whether
    /// it then waits for a reset. If not, there is nothing left to do.
    fn application(&self, machine: &mut Machine, record: &mut Record) -> Result<bool, Error> {
        while let Some(step) = self.steps.get(record.step) {
            if step.end == End::Kept {
                self.confirm(machine, record)?;
            }
            let wanted = match step.end {
                End::Kept | End::Stays => State::Confirmed,
                End::Reverted => State::Reverted,
            };
            if record.all(|state| state == wanted) {
                self.check_finished(machine, record);
                let next = record.step + 1;
                *record = Record::new(next, self.running(next).clone());
                // The counter is only raised by the next boot, so wait for that.
                #[cfg(feature = "rollback-counter")]
                if machine.counter().sim().inspect() != self.counter(&record.old) {
                    return Ok(true);
                }
                continue;
            }
            if record.states.contains(&State::Testing) {
                self.check_refused(machine, record);
                return Ok(true);
            }
            self.request(machine, record, step)?;
            self.check_refused(machine, record);
            return Ok(true);
        }
        Ok(false)
    }

    /// This is called whatever is running, and only does something if it is a
    /// new image.
    fn confirm(&self, machine: &mut Machine, record: &mut Record) -> Result<(), Error> {
        let slots = self.config.slots();
        let points = machine.board().points();
        let result = self
            .code
            .confirm(&mut machine.devices(), slots, &mut vec![0; self.buffer]);
        if result == Err(Error::PowerLoss) {
            record.update(State::after_lost_confirm);
            #[cfg(feature = "rollback-counter")]
            self.look_for_confirmation(machine, record);
            return result;
        }
        result?;
        if !record.states.contains(&State::Testing) {
            assert_eq!(machine.board().points(), points, "nothing to confirm");
            return Ok(());
        }
        record.update(|state| match state {
            State::Testing => vec![State::Confirmed],
            _ => vec![state],
        });
        record.end(machine);
        Ok(())
    }

    fn request(
        &self,
        machine: &mut Machine,
        record: &mut Record,
        step: &Step,
    ) -> Result<(), Error> {
        let image = &self.images[step.image];
        let slots = self.config.slots();
        let mut buffer = vec![0; self.buffer];
        self.code
            .clean_up(&mut machine.devices(), slots, &mut buffer)?;
        record.states = vec![State::Idle];
        record.ended = false;

        download(machine, self.trailer, image)?;
        // The step before this left the image that is running.
        record.old = self.running(record.step).clone();
        record.new = image.clone();
        record.end = step.end;
        if self.has_limits {
            machine.limit_reads(self.trailer, record.old.size(), image.size());
        }
        record.exhausted = machine.exhausted();
        let result = self
            .code
            .request(&mut machine.devices(), slots, &mut buffer);
        record.states = vec![match result {
            Err(Error::PowerLoss) => State::Unsure,
            _ => State::Requested,
        }];
        result
    }

    /// The image that is running before a step.
    fn running(&self, step: usize) -> &Image {
        let mut before = self.steps[..step].iter().rev();
        let kept = before.find(|step| step.end != End::Reverted);
        &self.images[kept.map_or(0, |step| step.image)]
    }

    /// Check that the other image is where it should be.
    fn check_finished(&self, machine: &Machine, record: &Record) {
        let (page, expected) = if record.states == [State::Confirmed] {
            (1, &record.old)
        } else {
            (0, &record.new)
        };
        let slot = self.config.slots().upgrade();
        machine.check_image(slot, page, expected).unwrap();
    }

    /// Check that nothing can replace an upgrade that is under way.
    fn check_refused(&self, machine: &mut Machine, record: &Record) {
        let under_way = |state| matches!(state, State::Requested | State::Testing);
        if !self.probe || !record.all(under_way) {
            return;
        }
        let slots = self.config.slots();
        let points = machine.board().points();
        let (devices, buffer) = (&mut machine.devices(), &mut vec![0; self.buffer]);
        let result = self.code.clean_up(devices, slots, buffer);
        assert_eq!(result, Err(Error::UpgradeInProgress));
        let result = self.code.request(devices, slots, buffer);
        assert_eq!(result, Err(Error::UpgradeInProgress));
        assert_eq!(machine.board().points(), points);
    }
}

/// Write an image to the upgrade slot, as the application would when it
/// downloads one after cleaning up.
pub fn download(machine: &mut Machine, trailer: u32, image: &Image) -> Result<(), Error> {
    let slot = machine.config().slots().upgrade();
    let page_size = machine.config().page_size();
    let flash = &mut *machine.devices()[slot.device()];
    // The rest of the last page stays blank, though nothing depends on that.
    let len = image
        .data()
        .len()
        .next_multiple_of(flash.write_size() as usize);
    let count = image.data().len().div_ceil(page_size as usize);
    let data = &image.pages(count).concat()[..len];
    for (page, start) in data
        .chunks(page_size as usize)
        .zip((0..).step_by(page_size as usize))
    {
        assert!(start + page_size <= trailer);
        flash.erase(slot.offset() + start, page_size)?;
        let blank = page.iter().all(|&byte| Some(byte) == flash.erased_value());
        if flash.has_ecc() || !blank {
            flash.write(slot.offset() + start, page)?;
        }
    }
    Ok(())
}

const REQUESTED: u8 = 1;
const STARTED: u8 = 2;
const TESTING: u8 = 3;
const CONFIRMED: u8 = 4;
const REVERT: u8 = 5;
const FINISHED: u8 = 6;
const REPLACING: u8 = 7;
const CLOSED: u8 = 8;

/// The marks that read as valid, and whether each of them is stable.
fn find_marks(machine: &Machine) -> Vec<(u8, bool)> {
    let config = machine.config();
    let slot = config.slots().upgrade();
    let page_size = config.page_size();
    let write_size = config.devices()[slot.device()].write_size();
    // Where each mark can be, in units from the end of the slot.
    let (unit, places) = if config.is_sectored() {
        let places = (REQUESTED..=REPLACING).flat_map(|mark| {
            let after = 2 * u32::from(REPLACING - mark);
            [(mark, after + 2), (mark, after + 1)]
        });
        (16u32.next_multiple_of(write_size), places.collect())
    } else {
        let a = [STARTED, TESTING, CONFIRMED, FINISHED, REPLACING].map(|mark| (mark, 2));
        let b = [REQUESTED, REVERT, FINISHED, REPLACING].map(|mark| (mark, 1));
        (page_size, [&a[..], &b].concat())
    };
    let mut places: Vec<_> = (places.into_iter())
        .map(|(mark, before_end)| (mark, slot.size() - before_end * unit))
        .collect();
    if config.is_sectored() {
        places.push((CLOSED, 0));
    }
    let is_valid = |mark, offset| {
        // One with bad ECC is not valid.
        machine.inspect(slot, offset, unit).is_ok_and(|data| {
            let mut hasher = Hasher::new();
            hasher.update(&data[..8]);
            hasher.update(&data[16..]);
            data[0] == mark && hasher.finish() == data[8..16]
        })
    };
    places
        .into_iter()
        .filter(|&(mark, offset)| is_valid(mark, offset))
        .map(|(mark, offset)| {
            let is_stable = machine.check_stable_in(slot, offset..offset + unit).is_ok();
            (mark, is_stable)
        })
        .collect()
}

/// Whether marks that cannot read differently later say that the upgrade is over.
#[cfg(feature = "rollback-counter")]
fn is_surely_over(machine: &Machine) -> bool {
    let found = find_marks(machine);
    let has_revert = found.iter().any(|&(mark, _)| mark == REVERT);
    found.into_iter().any(|(mark, is_stable)| {
        is_stable && (matches!(mark, FINISHED | CLOSED) || (mark == CONFIRMED && !has_revert))
    })
}

/// Check that a power loss never leaves marks that need a table without a valid
/// one, or makes a good old image look bad. The bootloader gives up the upgrade, or
/// replaces the image, which would hide it.
pub fn check_marks(machine: &mut Machine, buffer: usize) {
    let found: Vec<u8> = (find_marks(machine).into_iter().map(|(mark, _)| mark)).collect();
    let has = |mark| found.contains(&mark);
    // The old image is always good here, so it is never just replaced.
    assert!(!has(REPLACING), "marks {found:?}");
    if has(FINISHED) || has(CLOSED) || (has(CONFIRMED) && !has(REVERT)) {
        return;
    }
    if has(STARTED) || has(TESTING) || has(REVERT) {
        let buffer = &mut vec![0; buffer];
        let slots = *machine.config().slots();
        let table = RustCode.check_table(&mut machine.devices(), &slots, buffer);
        assert!(table.is_ok(), "marks {found:?} without a table");
    }
}
