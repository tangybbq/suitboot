// SPDX-License-Identifier: Apache-2.0

//! Runs a scenario over and over, losing power at different points.

use std::fmt;
use std::ops::Range;

use simflash::{Point, Unstable};
use suitboot::flash::Error;

use crate::config::Config;
use crate::machine::Machine;
use crate::rng::Rng;
use crate::trace;

/// Each operation has this many points at which power can be lost.
const POINTS: u64 = 4;

type Setup<'a> = Box<dyn Fn(&mut Machine) + 'a>;
type Code<'a> = Box<dyn Fn(&mut Machine) -> Result<(), Error> + 'a>;
type Check<'a> = Box<dyn Fn(&Machine) -> Result<(), String> + 'a>;

/// Something to test on one configuration.
pub struct Scenario<'a> {
    name: String,
    config: Config,
    setup: Setup<'a>,
    code: Code<'a>,
    check: Check<'a>,
    /// Where the trailer starts in the upgrade slot, if it may be unstable.
    unstable_trailer: Option<u32>,
    /// Where in the device of the upgrade slot a swap is prepared, if it shares
    /// pages with the marks.
    shared: Range<u32>,
}

impl<'a> Scenario<'a> {
    /// A scenario. `name` has to say what would be needed to create it again,
    /// such as the images that it uses, as it is part of the report of a
    /// failure.
    ///
    /// - `setup` prepares the flash. No power is lost during it.
    /// - `code` is everything that the system does from power on until it has
    ///   nothing left to do. After each reset it runs from the beginning, so
    ///   whatever it needs to know has to come from the flash.
    /// - `check` looks at the result of a run that completed. It is always
    ///   checked as well that no flash is left unstable, other than what
    ///   [`with_unstable_trailer`](Self::with_unstable_trailer) allows.
    pub fn new(
        name: impl Into<String>,
        config: &Config,
        setup: impl Fn(&mut Machine) + 'a,
        code: impl Fn(&mut Machine) -> Result<(), Error> + 'a,
        check: impl Fn(&Machine) -> Result<(), String> + 'a,
    ) -> Self {
        Scenario {
            name: name.into(),
            config: config.clone(),
            setup: Box::new(setup),
            code: Box::new(code),
            check: Box::new(check),
            unstable_trailer: None,
            shared: 0..0,
        }
    }

    /// Allow the trailer to be left unstable. It starts at `offset` in the
    /// upgrade slot, after any image data.
    ///
    /// A mark that was interrupted, but reads as valid, is not always written
    /// again. The marks are allowed to go bad once an upgrade has finished.
    ///
    /// On sectored flash, this also allows for a limit of preparing a swap. The
    /// copy of the last page and the table then share pages with the marks, so
    /// they cannot be erased, and what was written last is written again by every
    /// boot that finds it like that. A device that allows this once can refuse it
    /// after a second interruption, whether or not either was a loss. The request
    /// is then given up. [`Stats::exhausted`] counts these, and
    /// [`Machine::exhausted`] shows it. The scenario has to complete all the same.
    /// It is a failure if this takes only one interruption, or happens anywhere
    /// else.
    pub fn with_unstable_trailer(mut self, offset: u32) -> Self {
        self.unstable_trailer = Some(offset);
        self.shared = self.config.preparation_space(offset);
        self
    }

    /// A machine that is ready for the first boot.
    fn prepare(&self, seed: u64, unstable: Unstable) -> Machine {
        let mut machine = Machine::new(&self.config, seed, unstable);
        machine.set_expendable(self.shared.clone());
        (self.setup)(&mut machine);
        machine
    }

    /// Run a boot that has to complete, and check the result.
    fn complete(&self, machine: &mut Machine) -> Result<(), String> {
        machine
            .run(None, &self.code)?
            .map_err(|error| format!("failed with {error:?}, though power was not lost"))?;
        (self.check)(machine)?;
        let Some(trailer) = self.unstable_trailer else {
            return machine.check_stable();
        };
        let slots = self.config.slots();
        machine.check_stable_in(slots.primary(), 0..slots.primary().size())?;
        // A copy that was given up can still be in the page with the marks.
        let end = if machine.exhausted() > 0 {
            trailer - trailer % self.config.page_size()
        } else {
            trailer
        };
        machine.check_stable_in(slots.upgrade(), 0..end)
    }

    /// Run a boot that ends early.
    fn interrupt(&self, machine: &mut Machine, step: Step) -> Result<(), String> {
        match step {
            Step::Idle => machine.run(None, |_| Ok(()))?.map_err(|_| unreachable!()),
            Step::Cut(limit) => {
                let result = machine.run(Some(limit), &self.code)?;
                if machine.board().power_lost().is_none() {
                    return Err(format!("ended with {result:?} before power was lost"));
                }
                if result != Err(Error::PowerLoss) {
                    return Err(format!("returned {result:?} after power was lost"));
                }
                Ok(())
            }
        }
    }
}

/// A boot that ends before the scenario completes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Power is lost after this many points. Each write or erase has four.
    Cut(u64),
    /// The system resets before it changes any flash.
    Idle,
}

/// What a reset counts as if it comes after the erase of a page, but before
/// all of the page is written, while other flash is unstable.
///
/// Such a reset damages nothing, but it is in the middle of what the design
/// treats as one operation. When there is no unstable flash, it is always a
/// clean reset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WithinPage {
    /// It is a loss, as in `model/`.
    Loss,
    /// It is a clean reset, as after any other operation.
    Clean,
}

/// Which combinations of losses and resets to try.
///
/// A *loss* interrupts an operation, and leaves its flash unstable. A *clean
/// reset* comes after an operation, or before any. It damages nothing, but
/// flash that is already unstable may then read differently.
#[derive(Clone, Copy, Debug)]
pub struct Search {
    unstable: Unstable,
    losses: u32,
    resets: u32,
    within_page: WithinPage,
}

/// What a search did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// How many different sequences of boots were run to completion.
    pub runs: u64,
    /// How many further losses the simulated flash moved to where the
    /// operation had finished, to protect a unit with no rewrites left. They
    /// were not tested. For a first loss, this is a failure instead.
    pub adjusted: u64,
    /// In how many of the runs a device allowed no more rewrites where a swap was
    /// prepared, so a request was given up. See [`Scenario::with_unstable_trailer`].
    pub exhausted: u64,
}

impl Stats {
    /// Include the results of another search.
    pub fn add(&mut self, other: Stats) {
        self.runs += other.runs;
        self.adjusted += other.adjusted;
        self.exhausted += other.exhausted;
    }
}

/// How much of the limits has been used.
#[derive(Clone, Copy, Debug, Default)]
struct Spent {
    losses: u32,
    resets: u32,
}

/// A way to continue a sequence of boots.
#[derive(Clone, Copy, Debug)]
struct Candidate {
    step: Step,
    within_page: bool,
}

/// A sequence of boots that has been tested, and how it can continue.
struct Node {
    spent: Spent,
    candidates: Vec<Candidate>,
}

impl Search {
    /// One loss, with up to `resets` clean resets before and after it.
    /// Interrupted flash may read differently on each boot.
    pub fn single_loss(resets: u32) -> Self {
        Search {
            unstable: Unstable::Varying,
            losses: 1,
            resets,
            within_page: WithinPage::Loss,
        }
    }

    /// Several losses, with up to `resets` clean resets among them.
    /// Interrupted flash keeps what it first reads as.
    pub fn further_losses(losses: u32, resets: u32) -> Self {
        Search {
            unstable: Unstable::Held,
            losses,
            resets,
            within_page: WithinPage::Clean,
        }
    }

    /// Change what a reset within a page counts as.
    pub fn with_within_page(mut self, within_page: WithinPage) -> Self {
        self.within_page = within_page;
        self
    }

    /// Try every combination, with each of `seeds` for the flash.
    pub fn exhaustive(
        &self,
        scenario: &Scenario<'_>,
        seeds: Range<u64>,
    ) -> Result<Stats, Box<Failure>> {
        let mut stats = Stats::default();
        for seed in seeds {
            let root = self.visit(scenario, seed, &[], Spent::default(), false, &mut stats)?;
            if let Some(root) = root {
                self.descend(scenario, seed, &mut Vec::new(), root, &mut stats)?;
            }
        }
        Ok(stats)
    }

    fn descend(
        &self,
        scenario: &Scenario<'_>,
        seed: u64,
        steps: &mut Vec<Step>,
        node: Node,
        stats: &mut Stats,
    ) -> Result<(), Box<Failure>> {
        for Candidate { step, within_page } in node.candidates {
            steps.push(step);
            if let Some(next) = self.visit(scenario, seed, steps, node.spent, within_page, stats)? {
                self.descend(scenario, seed, steps, next, stats)?;
            }
            steps.pop();
        }
        Ok(())
    }

    /// Try one random combination for each of `seeds`, which also decides
    /// what the flash reads as. The scenario is run to completion after each
    /// of the losses and resets, and not only after the last.
    pub fn sample(
        &self,
        scenario: &Scenario<'_>,
        seeds: Range<u64>,
    ) -> Result<Stats, Box<Failure>> {
        let mut stats = Stats::default();
        for seed in seeds {
            let mut rng = Rng::new(seed);
            let mut steps = Vec::new();
            let mut next =
                self.visit(scenario, seed, &steps, Spent::default(), false, &mut stats)?;
            while let Some(node) = next {
                let Some(last) = node.candidates.last() else {
                    break;
                };
                // There is only ever one way to be idle, so choose it more
                // often than its share.
                let chosen = if last.step == Step::Idle && rng.below(4) == 0 {
                    *last
                } else {
                    node.candidates[rng.below(node.candidates.len())]
                };
                steps.push(chosen.step);
                next = self.visit(
                    scenario,
                    seed,
                    &steps,
                    node.spent,
                    chosen.within_page,
                    &mut stats,
                )?;
            }
        }
        Ok(stats)
    }

    /// Run one sequence of boots again, as given by a [`Failure`].
    pub fn replay(
        &self,
        scenario: &Scenario<'_>,
        seed: u64,
        steps: &[Step],
    ) -> Result<(), Box<Failure>> {
        let failure = |reason| self.failure(scenario, seed, steps, reason);
        let mut machine = self.run_steps(scenario, seed, steps)?;
        scenario.complete(&mut machine).map_err(failure)
    }

    /// Run every step of a sequence, but not the final boot.
    fn run_steps(
        &self,
        scenario: &Scenario<'_>,
        seed: u64,
        steps: &[Step],
    ) -> Result<Machine, Box<Failure>> {
        let mut machine = scenario.prepare(seed, self.unstable);
        for (index, &step) in steps.iter().enumerate() {
            scenario
                .interrupt(&mut machine, step)
                .map_err(|reason| self.failure(scenario, seed, &steps[..=index], reason))?;
        }
        Ok(machine)
    }

    /// Test the sequence `steps`, where `spent` and `within_page` describe
    /// the steps before the last, and the last. The result is `None` if it is
    /// past the limits, or the same as another sequence.
    fn visit(
        &self,
        scenario: &Scenario<'_>,
        seed: u64,
        steps: &[Step],
        mut spent: Spent,
        within_page: bool,
        stats: &mut Stats,
    ) -> Result<Option<Node>, Box<Failure>> {
        let failure = |reason| self.failure(scenario, seed, steps, reason);
        let mut machine = self.run_steps(scenario, seed, steps)?;
        let unstable = machine.check_stable().is_err();
        match steps.last() {
            None => (),
            Some(Step::Idle) => spent.resets += 1,
            Some(Step::Cut(limit)) => {
                let finished = machine.board().power_lost() == Some(Point::Finished);
                if finished && limit % POINTS != Point::Finished as u64 {
                    if spent.losses == 0 {
                        return Err(failure(
                            "this loss was moved, as the code writes a unit that has \
                             no rewrites left, but one loss could really interrupt it"
                                .into(),
                        ));
                    }
                    stats.adjusted += 1;
                    return Ok(None);
                }
                let counts = within_page && unstable && self.within_page == WithinPage::Loss;
                if finished && !counts {
                    spent.resets += 1;
                } else {
                    spent.losses += 1;
                }
            }
        }
        if spent.losses > self.losses || spent.resets > self.resets {
            return Ok(None);
        }

        scenario.complete(&mut machine).map_err(failure)?;
        stats.runs += 1;
        if machine.exhausted() > 0 {
            if steps.len() < 2 {
                return Err(failure("one interruption used every rewrite".into()));
            }
            stats.exhausted += 1;
        }

        let operations = machine.take_trace();
        let points = machine.board().points();
        assert_eq!(points, operations.len() as u64 * POINTS);
        let within_page = trace::within_page(&operations);
        // This leaves out most of what would be past the limits. The rest is
        // only known once it has been run.
        let (losses, resets) = (spent.losses < self.losses, spent.resets < self.resets);
        let mut candidates: Vec<_> = (0..points)
            .map(|limit| Candidate {
                step: Step::Cut(limit),
                within_page: within_page[(limit / POINTS) as usize],
            })
            .zip((0..POINTS).cycle())
            .filter(|(candidate, point)| {
                if *point == Point::Finished as u64 {
                    resets || (losses && candidate.within_page)
                } else {
                    losses
                }
            })
            .map(|(candidate, _)| candidate)
            .collect();
        // Being idle only makes a difference to flash that varies.
        if resets && unstable && self.unstable == Unstable::Varying {
            candidates.push(Candidate {
                step: Step::Idle,
                within_page: false,
            });
        }
        Ok(Some(Node { spent, candidates }))
    }

    fn failure(
        &self,
        scenario: &Scenario<'_>,
        seed: u64,
        steps: &[Step],
        reason: String,
    ) -> Box<Failure> {
        Box::new(Failure {
            scenario: scenario.name.clone(),
            config: scenario.config.to_string(),
            search: *self,
            seed,
            steps: steps.to_vec(),
            reason,
        })
    }
}

/// A sequence of boots that went wrong, with all that is needed to repeat it.
#[derive(Clone, Debug)]
pub struct Failure {
    scenario: String,
    config: String,
    search: Search,
    seed: u64,
    steps: Vec<Step>,
    reason: String,
}

impl Failure {
    /// The seed for the flash.
    pub fn seed(&self) -> u64 {
        self.seed
    }

    /// The boots before the final one, or up to the one that failed.
    pub fn steps(&self) -> &[Step] {
        &self.steps
    }

    /// What went wrong.
    pub fn reason(&self) -> &str {
        &self.reason
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "{}", self.reason)?;
        writeln!(f, "  scenario: {}", self.scenario)?;
        writeln!(f, "  configuration: {}", self.config)?;
        writeln!(f, "  search: {:?}", self.search)?;
        writeln!(f, "  seed: {}", self.seed)?;
        write!(f, "  steps: {:?}", self.steps)
    }
}

impl std::error::Error for Failure {}
