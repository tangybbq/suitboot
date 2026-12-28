// SPDX-License-Identifier: Apache-2.0

//! Several upgrades in a row, with power lost anywhere in them.
//!
//! What is wrong is the same as in `model/swap_model.py`: a confirmed image is
//! reverted, a reverted one comes back, a request is ignored, an image is
//! reverted without being tried, or the primary slot has anything broken or
//! unstable when its image would be started.
//!
//! To know which of these applies, a [`Record`] follows along outside the
//! flash. It has every state that the upgrade can be in, as a loss leaves more
//! than one.

use std::cell::{Cell, OnceCell, RefCell};

use sim::{
    Config, Image, Implementation as _, Machine, Rng, Scenario, Search, Stats, TrustAnchor,
    random_pages,
};
use suitboot::flash::Error;
use suitboot::hash::Hasher;

use crate::hash_swap::{Code, Room};
use crate::hash_table::is_sectored;
use crate::swap::tiny;
use crate::upgrades::{anchors, download, most_losses};
use crate::{part, seeds};

upgrade_on_both_in_parts! {
    one_page_survives_any_single_loss,
    two_pages_survive_any_single_loss,
    one_page_survives_further_losses,
    two_pages_survive_further_losses,
    one_upgrade_survives_any_single_loss,
    one_upgrade_survives_further_losses,
    one_upgrade_survives_three_losses,
    many_ways_to_be_interrupted,
    a_mark_can_go_bad_later,
    a_revert_lasts,
    a_confirmation_lasts,
    every_configuration_survives_a_single_loss,
    every_configuration_survives_further_losses,
}

/// An upgrade to do.
#[derive(Clone, Debug)]
struct Step {
    /// The pages of the new image, as for [`Image::new`].
    image: String,
    /// Whether to confirm it. If not, it has to be reverted.
    keep: bool,
}

/// Describe steps: the pages of each image, after a `+` if it is confirmed and
/// a `!` if it is reverted.
fn steps(text: &str) -> Vec<Step> {
    text.split_whitespace()
        .map(|step| Step {
            image: step[1..].into(),
            keep: step.starts_with('+'),
        })
        .collect()
}

/// What an upgrade has got to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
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
    /// anything.
    fn after_boot(self, changed: bool) -> (State, bool) {
        match self {
            State::Unsure if !changed => (State::Unsure, false),
            State::Unsure | State::Requested => (State::Testing, true),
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
struct Record {
    /// Which step is being done.
    step: usize,
    states: Vec<State>,
    /// How often a device had run out of rewrites when this was requested.
    exhausted: u32,
    old: Image,
    new: Image,
}

impl Record {
    fn new(old: Image) -> Self {
        Record {
            step: 0,
            states: vec![State::Idle],
            exhausted: 0,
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

    fn all(&self, condition: impl Fn(State) -> bool) -> bool {
        self.states.iter().all(|&state| condition(state))
    }

    /// Only keep the states that agree with what a boot did. `has_old` and `has_new` are
    /// whether the primary slot has these images.
    fn boot(&mut self, has_old: bool, has_new: bool, changed: bool) {
        let before = self.states.clone();
        self.update(|state| {
            let (after, is_new) = state.after_boot(changed);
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

/// See [`Lifetime::accepted`].
struct Accepted {
    images: Vec<Image>,
    anchors: Vec<TrustAnchor>,
    /// Whether no read has to go past the end of one. See [`anchors`].
    is_distinct: bool,
}

/// A sequence of upgrades on one configuration.
struct Lifetime {
    code: Code,
    config: Config,
    room: Room,
    /// The pages of the image that is there at first.
    first: String,
    steps: Vec<Step>,
    image_seed: u64,
    /// Whether to also check that what is not allowed is refused.
    probe: bool,
    buffer: usize,
    record: RefCell<Option<Record>>,
    /// Every image, and what makes the bootloader accept it.
    accepted: OnceCell<Accepted>,
}

impl Lifetime {
    fn new(code: Code, config: &Config, first: &str, steps: Vec<Step>) -> Self {
        let room = Room::new(code, config);
        Lifetime {
            code,
            config: config.clone(),
            room,
            first: first.into(),
            steps,
            image_seed: 1,
            probe: false,
            buffer: room.buffer as usize,
            record: RefCell::new(None),
            accepted: OnceCell::new(),
        }
    }

    fn image(&self, pages: &str) -> Image {
        // Images without metadata do not say how long they are. If one is the start
        // of another, what follows it in a slot can make it look like the other. A
        // letter then stands for something else in each size.
        let salt = if self.has_prefix() {
            (pages.len() as u64) << 32
        } else {
            0
        };
        Image::new(&self.config, self.image_seed ^ salt, pages).truncated(self.room.image)
    }

    /// Every image, once.
    fn names(&self) -> Vec<&str> {
        let mut names = vec![self.first.as_str()];
        for step in &self.steps {
            if !names.contains(&step.image.as_str()) {
                names.push(&step.image);
            }
        }
        names
    }

    fn has_prefix(&self) -> bool {
        let names: Vec<_> = self
            .names()
            .into_iter()
            .map(|name| name.replace('_', "-"))
            .collect();
        names.iter().any(|name| {
            let mut others = names.iter().filter(|other| other.len() != name.len());
            others.any(|other| other.starts_with(name.as_str()))
        })
    }

    fn accepted(&self) -> &Accepted {
        self.accepted.get_or_init(|| {
            let names = self.names().into_iter();
            let images: Vec<_> = names.map(|pages| self.image(pages)).collect();
            // A blank image can still be the start of another. The first that
            // matches is used, and says how much there is to move.
            let (anchors, is_distinct) = anchors(&images.iter().collect::<Vec<_>>());
            Accepted {
                images,
                anchors,
                is_distinct,
            }
        })
    }

    /// Whether the primary slot has this image.
    fn has(&self, machine: &Machine, image: &Image) -> bool {
        let slot = self.config.slots().primary();
        machine.check_image(slot, 0, image).is_ok()
    }

    fn scenario(&self) -> Scenario<'_> {
        let name = format!(
            "{} from {:?}, {:?}, image seed {}, buffer {}, probe {}",
            self.code.name(),
            self.first,
            self.steps,
            self.image_seed,
            self.buffer,
            self.probe,
        );
        Scenario::new(
            name,
            &self.config,
            |machine| {
                let slot = self.config.slots().primary();
                let first = self.image(&self.first);
                machine.load(slot, 0, &first);
                self.record.replace(Some(Record::new(first)));
            },
            |machine| {
                let mut record = self.record.borrow_mut();
                self.run(machine, record.as_mut().unwrap())
            },
            |_| Ok(()),
        )
        .with_unstable_trailer(self.room.trailer)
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
        check_marks(machine, self.room);
        let slots = self.config.slots();
        let points = machine.board().points();
        let accepted = self.accepted();
        let buffer = &mut vec![0; self.buffer];
        let result = self
            .code
            .boot(&mut machine.devices(), slots, &accepted.anchors, buffer);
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
            return Err(Error::PowerLoss);
        }
        machine.check_start(&result?, &accepted.images).unwrap();
        stable.unwrap();
        let has_old = self.has(machine, &record.old);
        record.boot(has_old, has_new, machine.board().points() != points);
        if record.all(State::is_over) {
            machine.board().upgrade_finished();
        }
        Ok(())
    }

    /// Do what the image that is running would do next. The result is whether
    /// it then waits for a reset. If not, there is nothing left to do.
    fn application(&self, machine: &mut Machine, record: &mut Record) -> Result<bool, Error> {
        while let Some(step) = self.steps.get(record.step) {
            if step.keep {
                self.confirm(machine, record)?;
            }
            let wanted = if step.keep {
                State::Confirmed
            } else {
                State::Reverted
            };
            if record.all(|state| state == wanted) {
                self.check_finished(machine, record);
                *record = Record {
                    step: record.step + 1,
                    ..Record::new(self.image(self.running(record.step + 1)))
                };
                continue;
            }
            if record.states.contains(&State::Testing) {
                self.check_refused(machine, record);
                return Ok(true);
            }
            self.request(machine, record, &self.image(&step.image))?;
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
        machine.board().upgrade_finished();
        Ok(())
    }

    fn request(
        &self,
        machine: &mut Machine,
        record: &mut Record,
        image: &Image,
    ) -> Result<(), Error> {
        let slots = self.config.slots();
        let mut buffer = vec![0; self.buffer];
        self.code
            .clean_up(&mut machine.devices(), slots, &mut buffer)?;
        record.states = vec![State::Idle];

        download(machine, self.room, image)?;
        // The step before this left the image that is running.
        record.old = self.image(self.running(record.step));
        record.new = image.clone();
        if self.accepted().is_distinct {
            machine.limit_reads(self.room.trailer, record.old.size(), image.size());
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

    /// The pages of the image that is running before a step.
    fn running(&self, step: usize) -> &str {
        self.steps[..step]
            .iter()
            .rev()
            .find(|step| step.keep)
            .map_or(&self.first, |step| &step.image)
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

/// The images of several upgrades: the first one, and then the [`steps`].
pub type Images = (&'static str, &'static str);

/// Images of one page. These confirm, start again with the marks of that,
/// revert, and ask for the same upgrade again. The
/// others have pages that are blank or do not change.
const ONE_PAGE: [Images; 3] = [("a", "+b !c +c"), ("a", "!a +- !b"), ("-", "+a !-")];

/// The same with up to two pages, so that the images can differ in size and
/// have pages that are repeated or move.
const TWO_PAGES: [Images; 3] = [
    ("ab", "+cd !ef +ef"),
    ("ab", "!bc +b !c-"),
    ("a", "+-a !aa +c"),
];

/// Fewer upgrades, for searches that go further. Each cleans up after both a
/// revert and a confirmation, or has only one upgrade.
const SHORT: [Images; 2] = [("a", "+b"), ("a", "!b +b !c")];

/// How many seeds [`many_ways_to_be_interrupted`] tries for each search.
const SAMPLES: u64 = 3000;

/// Every tiny configuration, with those that have a limited page for images of
/// `count` pages.
fn configs(count: u32) -> Vec<Config> {
    let mut configs = tiny();
    configs.extend([Config::tiny_shared(count), Config::tiny_shared_pair(count)]);
    configs
}

/// Search every combination of configurations, images and seeds that is in one
/// part of the work.
pub fn exhaustive(
    code: Code,
    configs: &[Config],
    images: &[Images],
    search: Search,
    count: u64,
    index: usize,
) {
    let mut total = Stats::default();
    let work = configs.iter().flat_map(|config| {
        images
            .iter()
            .flat_map(move |images| (0..count).map(move |seed| (config, images, seed)))
    });
    for (config, (first, text), seed) in part(work, index) {
        let lifetime = Lifetime::new(code, config, first, steps(text));
        match search.exhaustive(&lifetime.scenario(), seed..seed + 1) {
            Ok(stats) => total.add(stats),
            Err(failure) => panic!("{failure}"),
        }
    }
    println!("{search:?}: {total:?}");
}

fn one_page_survives_any_single_loss(code: Code, index: usize) {
    let search = Search::single_loss(1);
    exhaustive(code, &configs(1), &ONE_PAGE, search, seeds(code, 3), index);
}

fn two_pages_survive_any_single_loss(code: Code, index: usize) {
    let search = Search::single_loss(1);
    exhaustive(code, &configs(2), &TWO_PAGES, search, 1, index);
}

/// More resets let interrupted flash change more often.
fn one_upgrade_survives_any_single_loss(code: Code, index: usize) {
    let search = Search::single_loss(2);
    exhaustive(code, &configs(1), &SHORT[..1], search, 1, index);
}

fn one_page_survives_further_losses(code: Code, index: usize) {
    let search = Search::further_losses(2, 0);
    exhaustive(code, &configs(1), &ONE_PAGE, search, 1, index);
}

fn two_pages_survive_further_losses(code: Code, index: usize) {
    let search = Search::further_losses(2, 0);
    exhaustive(code, &configs(2), &TWO_PAGES[..2], search, 1, index);
}

fn one_upgrade_survives_further_losses(code: Code, index: usize) {
    let search = Search::further_losses(2, 1);
    exhaustive(code, &configs(1), &SHORT[..1], search, 1, index);
}

/// `docs/swap.md` only promises this if the upgrade slot is not sectored.
fn one_upgrade_survives_three_losses(code: Code, index: usize) {
    let mut configs = configs(1);
    configs.retain(|config| !is_sectored(config));
    let search = Search::further_losses(3, 0);
    exhaustive(code, &configs, &SHORT[..1], search, 1, index);
}

/// An interrupted erase can leave any of the table and the marks intact, so
/// this tries many seeds. An exhaustive search has the same few at every point.
fn many_ways_to_be_interrupted(code: Code, index: usize) {
    sample_images(code, &configs(1), &SHORT, seeds(code, SAMPLES), index);
}

/// Sample every combination of configurations and images that is in one part of the
/// work, with `count` seeds for each search.
pub fn sample_images(code: Code, configs: &[Config], images: &[Images], count: u64, index: usize) {
    let mut total = Stats::default();
    let work = configs
        .iter()
        .flat_map(|config| images.iter().map(move |images| (config, images)));
    for (config, (first, text)) in part(work, index) {
        let lifetime = Lifetime::new(code, config, first, steps(text));
        let most = most_losses(config);
        for search in [Search::single_loss(2), Search::further_losses(most, 2)] {
            match search.sample(&lifetime.scenario(), 0..count) {
                Ok(stats) => total.add(stats),
                Err(failure) => panic!("{failure}"),
            }
        }
    }
    println!("{total:?}");
}

/// A mark that was interrupted can be seen on one boot and not on another. It
/// takes two pages to be interrupted between them, and many seeds. C gets them
/// all as well, as the first ten do not show whether a revert that has begun
/// takes precedence over a confirmation.
fn a_mark_can_go_bad_later(code: Code, index: usize) {
    let search = Search::single_loss(1);
    exhaustive(code, &configs(2), &[("aa", "+bb")], search, 40, index);
}

/// An upgrade that has been tested, and what happens to it next.
fn after_the_test(
    code: Code,
    machine: &mut Machine,
    room: Room,
    next: impl FnOnce(&mut Machine, &mut [u8]),
) {
    let config = machine.config().clone();
    let image = |page| Image::new(&config, 1, page).truncated(room.image);
    let buffer = &mut vec![0; room.buffer as usize];
    let slots = config.slots();
    machine.load(slots.primary(), 0, &image("a"));
    code.clean_up(&mut machine.devices(), slots, buffer)
        .unwrap();
    download(machine, room, &image("b")).unwrap();
    code.request(&mut machine.devices(), slots, buffer).unwrap();
    let anchors = ["a", "b"].map(|page| image(page).trust_anchor());
    code.boot(&mut machine.devices(), slots, &anchors, buffer)
        .unwrap();
    next(machine, buffer);
}

/// Check that a power loss never leaves marks that need a table without a valid
/// one, or makes a good old image look bad. The bootloader gives up the upgrade, or
/// replaces the image, which would hide it.
fn check_marks(machine: &mut Machine, room: Room) {
    const REQUESTED: u8 = 1;
    const STARTED: u8 = 2;
    const TESTING: u8 = 3;
    const CONFIRMED: u8 = 4;
    const REVERT: u8 = 5;
    const FINISHED: u8 = 6;
    const REPLACING: u8 = 7;
    const CLOSED: u8 = 8;
    let config = machine.config().clone();
    let slot = config.slots().upgrade();
    let page_size = config.page_size();
    let write_size = config.devices()[slot.device()].write_size();
    let sectored = is_sectored(&config);
    // Where each mark can be, in units from the end of the slot.
    let (unit, places) = if sectored {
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
    let is_valid = |mark, offset| {
        // One with bad ECC is not valid.
        machine.inspect(slot, offset, unit).is_ok_and(|data| {
            let mut hasher = Hasher::new();
            hasher.update(&data[..8]);
            hasher.update(&data[16..]);
            data[0] == mark && hasher.finish() == data[8..16]
        })
    };
    let found: Vec<u8> = places
        .into_iter()
        .filter(|&(mark, before_end)| is_valid(mark, slot.size() - before_end * unit))
        .map(|(mark, _)| mark)
        .collect();
    let has = |mark| found.contains(&mark);
    // The old image is always good here, so it is never just replaced.
    assert!(!has(REPLACING), "marks {found:?}");
    if has(FINISHED) || (sectored && is_valid(CLOSED, 0)) || (has(CONFIRMED) && !has(REVERT)) {
        return;
    }
    if has(STARTED) || has(TESTING) || has(REVERT) {
        let buffer = &mut vec![0; room.buffer as usize];
        let table = sim::RustCode.check_table(&mut machine.devices(), config.slots(), buffer);
        assert!(table.is_ok(), "marks {found:?} without a table");
    }
}

/// Boot, and check that the primary slot has this image.
fn boot_to(code: Code, machine: &mut Machine, room: Room, page: &str) -> Result<(), Error> {
    let config = machine.config().clone();
    let slots = config.slots();
    let buffer = &mut vec![0; room.buffer as usize];
    let images = ["a", "b"].map(|page| Image::new(&config, 1, page).truncated(room.image));
    let anchors = images.each_ref().map(Image::trust_anchor);
    check_marks(machine, room);
    let start = code.boot(&mut machine.devices(), slots, &anchors, buffer)?;
    machine.check_start(&start, &images).unwrap();
    let size = slots.primary().size();
    machine.check_stable_in(slots.primary(), 0..size).unwrap();
    let image = Image::new(&config, 1, page).truncated(room.image);
    let found = machine.inspect(slots.primary(), 0, image.data().len() as u32);
    assert_eq!(found.as_deref(), Ok(image.data()));
    Ok(())
}

/// Search these with enough seeds for an erase to be interrupted in many ways.
fn search_ends(code: Code, name: &str, index: usize, run: impl Fn(&Config, Room, Search) -> Stats) {
    let mut total = Stats::default();
    for config in part(configs(1), index) {
        let room = Room::new(code, &config);
        for search in [Search::single_loss(1), Search::further_losses(2, 0)] {
            total.add(run(&config, room, search));
        }
    }
    println!("{name}: {total:?}");
}

/// Let whatever is unstable read differently, the first time that the upgrade is
/// found to be over. What is interrupted after that belongs to cleaning up, and is
/// still held.
fn end_once(machine: &Machine, ended: &Cell<bool>) {
    if !ended.replace(true) {
        machine.board().upgrade_finished();
    }
}

/// Wherever a revert and the cleaning up after it are interrupted, the old
/// image is there from then on.
fn a_revert_lasts(code: Code, index: usize) {
    search_ends(code, "reverted", index, |config, room, search| {
        let ended = Cell::new(false);
        let scenario = Scenario::new(
            "revert, and clean up",
            config,
            |machine: &mut Machine| {
                ended.set(false);
                after_the_test(code, machine, room, |_, _| ());
            },
            |machine: &mut Machine| {
                boot_to(code, machine, room, "a")?;
                end_once(machine, &ended);
                let buffer = &mut vec![0; room.buffer as usize];
                code.clean_up(&mut machine.devices(), config.slots(), buffer)?;
                boot_to(code, machine, room, "a")?;
                // This replaces "closed", which may have been interrupted.
                let image = Image::new(config, 1, "c").truncated(room.image);
                download(machine, room, &image)?;
                boot_to(code, machine, room, "a")
            },
            |_| Ok(()),
        )
        .with_unstable_trailer(room.trailer);
        search
            .exhaustive(&scenario, 0..seeds(code, 24))
            .unwrap_or_else(|failure| panic!("{failure}"))
    });
}

/// Once the application has recorded that it wants to keep the image, it is
/// there from then on, even if nothing else was recorded.
fn a_confirmation_lasts(code: Code, index: usize) {
    search_ends(code, "confirmed", index, |config, room, search| {
        let ended = Cell::new(false);
        let scenario = Scenario::new(
            "boot after confirming",
            config,
            |machine: &mut Machine| {
                ended.set(false);
                after_the_test(code, machine, room, |machine, buffer| {
                    // This writes "confirmed" and then "finished", which is on both
                    // pages if the marks have pages of their own. Each takes as
                    // long. Find how long, and stop after the first.
                    let marks = if is_sectored(config) { 2 } else { 3 };
                    let slots = config.slots();
                    let slot = slots.upgrade();
                    let before = machine.inspect(slot, 0, slot.size()).unwrap();
                    let mut confirm = |machine: &mut Machine, limit| {
                        machine
                            .run(limit, |machine| {
                                code.confirm(&mut machine.devices(), slots, buffer)
                            })
                            .unwrap()
                    };
                    confirm(machine, None).unwrap();
                    let points = machine.board().points();
                    machine.load_bytes(slot, 0, &before);
                    let result = confirm(machine, Some(points / marks - 1));
                    assert_eq!(result, Err(Error::PowerLoss));
                    machine.check_stable().unwrap();
                });
            },
            |machine: &mut Machine| {
                boot_to(code, machine, room, "b")?;
                end_once(machine, &ended);
                boot_to(code, machine, room, "b")?;
                let buffer = &mut vec![0; room.buffer as usize];
                code.clean_up(&mut machine.devices(), config.slots(), buffer)?;
                boot_to(code, machine, room, "b")?;
                // This replaces "closed", which may have been interrupted.
                let image = Image::new(config, 1, "c").truncated(room.image);
                download(machine, room, &image)?;
                boot_to(code, machine, room, "b")
            },
            |_| Ok(()),
        )
        .with_unstable_trailer(room.trailer);
        search
            .exhaustive(&scenario, 0..seeds(code, 24))
            .unwrap_or_else(|failure| panic!("{failure}"))
    });
}

/// Sample every configuration, with random images of random sizes.
fn sample(code: Code, search: impl Fn(&Config) -> Search, index: usize) {
    let mut total = Stats::default();
    for (number, config) in part(Config::all().iter().enumerate(), index) {
        let most = Room::new(code, config).pages(config);
        let walks = if config.page_size() > 4096 { 2 } else { 10 };
        let walks = seeds(code, walks);
        for walk in 0..walks {
            let seed = number as u64 * 1000 + walk;
            let mut rng = Rng::new(seed);
            // If a blank image is the start of another, a copy that is made in advance can
            // turn one into the other. An image with metadata says how long it is.
            let mut lifetime = loop {
                let mut size = || 1 + rng.below(most);
                let sizes = [size(), size(), size(), size()];
                let (first, second) = random_pages(&mut rng, sizes[0], sizes[1]);
                let (third, fourth) = random_pages(&mut rng, sizes[2], sizes[3]);
                let [second, third, fourth] =
                    [second, third, fourth].map(|pages| pages + ["", "/", "."][rng.below(3)]);
                let text = format!("!{second} +{second} +{third} !{fourth}");
                let mut lifetime = Lifetime::new(code, config, &first, steps(&text));
                lifetime.image_seed = seed;
                if lifetime.accepted().is_distinct {
                    break lifetime;
                }
            };
            lifetime.probe = true;
            lifetime.buffer += rng.below(config.page_size() as usize);
            match search(config).sample(&lifetime.scenario(), seed..seed + 3) {
                Ok(stats) => total.add(stats),
                Err(failure) => panic!("{failure}"),
            }
        }
    }
    println!("samples: {total:?}");
}

fn every_configuration_survives_a_single_loss(code: Code, index: usize) {
    sample(code, |_| Search::single_loss(3), index);
}

fn every_configuration_survives_further_losses(code: Code, index: usize) {
    sample(
        code,
        |config| Search::further_losses(most_losses(config), 2),
        index,
    );
}
