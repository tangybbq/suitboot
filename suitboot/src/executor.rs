// SPDX-License-Identifier: Apache-2.0

//! Runs the commands that a front end gives.
//!
//! They come from metadata that is authenticated, but that is all that is
//! known about it. What has to be true before an image is swapped or started
//! is checked here, so metadata that leaves out a check is refused.

use crate::buffer::Buffer;
use crate::command::{COMPONENTS, Command, PRIMARY, Parameters, UPGRADE};
use crate::digest::DigestHasher;
use crate::error::Error;
use crate::flash::Flash;
use crate::front_end::Content;
use crate::image::{ImageView, Located, check_pages};
use crate::marks::Mark;
use crate::pages::Reading;
use crate::swap::Swap;
use crate::upgrade::Upgrade;

/// Where to start an image that was authenticated in this boot.
///
/// Only [`boot`](crate::boot::boot) gives one, so a bootloader that starts
/// nothing else never starts an image that was not authenticated. It no longer
/// means anything once the primary slot has changed.
#[derive(Debug, PartialEq, Eq)]
#[must_use = "this is the only way to find out what to start"]
pub struct Start {
    device: usize,
    offset: u32,
}

impl Start {
    /// The position of the device in the list of devices.
    pub fn device(&self) -> usize {
        self.device
    }

    /// Where the image starts in that device, as its metadata says. This is
    /// after any header.
    pub fn offset(&self) -> u32 {
        self.offset
    }
}

/// A swap that a command can do, and what goes with it.
#[derive(Debug)]
pub(crate) struct PendingSwap<'a> {
    upgrade: &'a Upgrade,
    swap: Swap<'a>,
    located: Located,
    /// What to record before the first page changes, if anything.
    mark: Option<Mark>,
}

impl<'a> PendingSwap<'a> {
    /// `located` has to be for the same swap.
    pub(crate) fn new(
        upgrade: &'a Upgrade,
        swap: Swap<'a>,
        located: Located,
        mark: Option<Mark>,
    ) -> Self {
        PendingSwap {
            upgrade,
            swap,
            located,
            mark,
        }
    }
}

/// What is known about one component.
#[derive(Clone, Copy, Debug)]
struct Component<'a> {
    /// The image, or `None` if there is nothing that a command may use.
    image: Option<ImageView<'a>>,
    parameters: Parameters,
    /// Whether the content was found to match the parameters, and nothing has
    /// been written to it since.
    matches: bool,
}

/// The state that the commands work on.
#[derive(Debug)]
pub(crate) struct Executor<'a> {
    /// Where the parts of the image are, whichever component it is in.
    content: Content,
    components: [Component<'a>; COMPONENTS],
    /// Which one is set, or `None` at first. It is always one that exists.
    current: Option<u32>,
    pending: Option<PendingSwap<'a>>,
    has_written: bool,
    has_swapped: bool,
}

impl<'a> Executor<'a> {
    fn new(
        content: Content,
        images: [Option<ImageView<'a>>; COMPONENTS],
        pending: Option<PendingSwap<'a>>,
    ) -> Self {
        let component = |image| Component {
            image,
            parameters: Parameters::default(),
            matches: false,
        };
        Executor {
            content,
            components: images.map(component),
            current: None,
            pending,
            has_written: false,
            has_swapped: false,
        }
    }

    /// For the image in the primary slot, which can be checked and started.
    pub(crate) fn for_primary(content: Content, image: ImageView<'a>) -> Self {
        Self::new(content, [Some(image), None], None)
    }

    /// For an image that is to be installed. Until it is, there is nothing to
    /// check in the primary slot, which may have parts of both images.
    pub(crate) fn for_install(
        content: Content,
        image: ImageView<'a>,
        pending: PendingSwap<'a>,
    ) -> Self {
        Self::new(content, [None, Some(image)], Some(pending))
    }

    /// Whether anything in flash may have changed.
    pub(crate) fn has_written(&self) -> bool {
        self.has_written
    }

    /// Whether the image was installed.
    pub(crate) fn has_swapped(&self) -> bool {
        self.has_swapped
    }

    /// The image of the current component, if it is known to match.
    pub(crate) fn matched(&self) -> Option<ImageView<'a>> {
        let component = &self.components[self.current? as usize];
        component.image.filter(|_| component.matches)
    }

    /// The current component, which has to have been set.
    fn current(&mut self) -> Result<&mut Component<'a>, Error> {
        let index = self.current.ok_or(Error::CommandRefused)?;
        Ok(&mut self.components[index as usize])
    }

    /// Run one command. The result is where to start the image, if this was the
    /// command to do that. It has to be the last one.
    ///
    /// If this fails, no other command may be run.
    pub(crate) fn execute(
        &mut self,
        devices: &mut [&mut dyn Flash],
        command: &Command,
        buffer: &mut Buffer<'_>,
    ) -> Result<Option<Start>, Error> {
        match command {
            Command::SetComponentIndex(index) => self.set_component_index(*index)?,
            Command::OverrideParameters(parameters) => self.override_parameters(parameters)?,
            Command::ImageMatch => self.image_match(devices, buffer)?,
            Command::Swap => self.swap(devices, buffer)?,
            Command::Invoke => return self.invoke().map(Some),
        }
        Ok(None)
    }

    fn set_component_index(&mut self, index: u32) -> Result<(), Error> {
        if index as usize >= COMPONENTS {
            return Err(Error::CommandRefused);
        }
        self.current = Some(index);
        Ok(())
    }

    fn override_parameters(&mut self, new: &Parameters) -> Result<(), Error> {
        let parameters = &mut self.current()?.parameters;
        if new.image_digest.is_some() {
            parameters.image_digest = new.image_digest;
        }
        if new.image_size.is_some() {
            parameters.image_size = new.image_size;
        }
        if new.source_component.is_some() {
            parameters.source_component = new.source_component;
        }
        Ok(())
    }

    fn image_match(
        &mut self,
        devices: &[&mut dyn Flash],
        buffer: &mut Buffer<'_>,
    ) -> Result<(), Error> {
        let content = self.content;
        let component = self.current()?;
        component.matches = false;
        let (Some(image), Some(digest), Some(size)) = (
            component.image,
            component.parameters.image_digest,
            component.parameters.image_size,
        ) else {
            return Err(Error::CommandRefused);
        };
        // The front end may have the other one from something that is not
        // signed.
        if size != content.size {
            return Err(Error::NotAuthenticated);
        }
        let mut hasher = DigestHasher::like(&digest);
        image.hash(devices, content.offset, content.size, &mut hasher, buffer)?;
        if hasher.finish() != digest {
            return Err(Error::NotAuthenticated);
        }
        component.matches = true;
        Ok(())
    }

    fn swap(
        &mut self,
        devices: &mut [&mut dyn Flash],
        buffer: &mut Buffer<'_>,
    ) -> Result<(), Error> {
        let source = self.current()?.parameters.source_component;
        if self.current != Some(PRIMARY) || source != Some(UPGRADE) {
            return Err(Error::CommandRefused);
        }
        let source = &self.components[UPGRADE as usize];
        let (true, Some(image)) = (source.matches, source.image) else {
            return Err(Error::CommandRefused);
        };
        let pending = self.pending.take().ok_or(Error::CommandRefused)?;
        check_pages(devices, pending.swap.table(), &pending.located, buffer)?;

        // From here on, nothing that was found out about either still counts.
        self.has_written = true;
        for component in &mut self.components {
            component.image = None;
            component.matches = false;
        }
        if let Some(mark) = pending.mark {
            pending.upgrade.write(devices, mark, buffer)?;
        }
        pending.swap.run(devices, buffer)?;
        self.has_swapped = true;
        // The source is now the other image, which has metadata of its own, so
        // there is nothing to compare it with.
        let primary = ImageView::primary(image.pages(), Reading::Stable);
        self.components[PRIMARY as usize].image = Some(primary);
        Ok(())
    }

    fn invoke(&mut self) -> Result<Start, Error> {
        // Only the primary slot is ever started.
        if self.current != Some(PRIMARY) {
            return Err(Error::CommandRefused);
        }
        let image = self.matched().ok_or(Error::CommandRefused)?;
        let content = &self.content;
        // As the content matches, it is within the image, and nothing here can
        // overflow. If there is none, there is nowhere to start.
        if content.start < content.offset || content.start - content.offset >= content.size {
            return Err(Error::ImageBounds);
        }
        let slot = image.pages().primary_slot();
        Ok(Start {
            device: slot.device(),
            offset: slot.offset() + content.start,
        })
    }
}

/// Each thing that is refused, with commands that no front end here gives.
#[cfg(all(test, feature = "digest-sha256"))]
mod tests {
    use super::*;
    use crate::command::{Sequence, Synthesized};
    use crate::digest::Digest;
    use crate::layout::{Layout, Slot};
    use crate::swap::Direction;
    use crate::table;
    use crate::test_flash::TestFlash;

    const PAGE: usize = 64;

    /// The start of the primary slot, which is not that of its device.
    const PRIMARY_SLOT: usize = PAGE;
    const UPGRADE_SLOT: usize = 3 * PAGE;

    /// The images fill two pages. The digest covers all but the first and the
    /// last 8 bytes.
    const CONTENT: Content = Content {
        offset: 8,
        size: 112,
        start: 24,
    };

    fn image(first: u8) -> [u8; 2 * PAGE] {
        core::array::from_fn(|index| first + index as u8 / 5)
    }

    fn digest(image: &[u8]) -> Digest {
        let mut hasher = DigestHasher::like(&Digest::Sha256([0; 32]));
        hasher.update(image);
        hasher.finish()
    }

    /// The parameters that the image matches.
    fn good(image: &[u8]) -> Parameters {
        Parameters {
            image_digest: Some(digest(&image[8..120])),
            image_size: Some(112),
            source_component: None,
        }
    }

    fn with_source(source: u32) -> Command {
        Command::OverrideParameters(Parameters {
            source_component: Some(source),
            ..Parameters::default()
        })
    }

    struct Setup {
        flash: TestFlash,
    }

    /// Run commands up to the first that fails, or that starts the image.
    fn run(
        executor: &mut Executor<'_>,
        devices: &mut [&mut dyn Flash],
        commands: &[Command],
        buffer: &mut Buffer<'_>,
    ) -> Result<Option<Start>, Error> {
        for command in commands {
            let start = executor.execute(devices, command, buffer)?;
            if start.is_some() {
                return Ok(start);
            }
        }
        Ok(None)
    }

    impl Setup {
        /// An upgrade that was requested, from image 1 to image 100.
        fn new() -> Self {
            let mut flash = TestFlash::new(PAGE as u32, 8);
            flash.data[PRIMARY_SLOT..][..2 * PAGE].copy_from_slice(&image(1));
            flash.data[UPGRADE_SLOT..][..2 * PAGE].copy_from_slice(&image(100));
            flash.data[UPGRADE_SLOT + 2 * PAGE..][..PAGE].copy_from_slice(&image(1)[PAGE..]);
            let mut setup = Setup { flash };
            setup.with_layout(|devices, layout, buffer| {
                table::write(devices, layout, 2, buffer).unwrap();
            });
            setup.flash.changes = 0;
            setup
        }

        fn with_layout<R>(
            &mut self,
            call: impl FnOnce(&mut [&mut dyn Flash], &Layout, &mut Buffer<'_>) -> R,
        ) -> R {
            let devices: &mut [&mut dyn Flash] = &mut [&mut self.flash];
            let primary = Slot::new(0, PRIMARY_SLOT as u32, 2 * PAGE as u32);
            let upgrade = Slot::new(0, UPGRADE_SLOT as u32, 13 * PAGE as u32);
            let layout = Layout::new(devices, primary, upgrade).unwrap();
            let mut data = [0; PAGE];
            let mut buffer = Buffer::new(&layout, &mut data).unwrap();
            call(devices, &layout, &mut buffer)
        }

        /// Run commands for the image in the primary slot.
        fn primary(
            &mut self,
            content: Content,
            commands: &[Command],
        ) -> Result<Option<Start>, Error> {
            self.with_layout(|devices, layout, buffer| {
                let upgrade = Upgrade::open(devices, layout, buffer).unwrap();
                let image = ImageView::primary(upgrade.table().pages(), Reading::Stable);
                let mut executor = Executor::for_primary(content, image);
                run(&mut executor, devices, commands, buffer)
            })
        }

        /// Run commands to install the new image, and say whether it was.
        fn install(&mut self, commands: &[Command]) -> (Result<Option<Start>, Error>, bool) {
            self.with_layout(|devices, layout, buffer| {
                let upgrade = Upgrade::open(devices, layout, buffer).unwrap();
                let table = upgrade.table();
                let swap = Swap::find(devices, table, Direction::Install, buffer).unwrap();
                let located = Located::new(swap.progress(), Reading::Stable);
                let new = Direction::Install.target();
                let image = ImageView::swapped(table.pages(), new, &located);
                let pending = PendingSwap::new(&upgrade, swap, located, Some(Mark::Started));
                let mut executor = Executor::for_install(CONTENT, image, pending);
                let result = run(&mut executor, devices, commands, buffer);
                (result, executor.has_swapped())
            })
        }

        /// Check that these are refused, and change nothing.
        fn refuses(&mut self, commands: &[Command], expected: Error) {
            let result = self.install(commands);
            assert_eq!(result, (Err(expected), false), "{commands:?}");
            assert_eq!(self.flash.changes, 0, "{commands:?}");
        }
    }

    /// Everything that comes before a swap that is allowed.
    fn before_swap() -> [Command; 6] {
        [
            Command::SetComponentIndex(UPGRADE),
            Command::OverrideParameters(good(&image(100))),
            Command::ImageMatch,
            Command::SetComponentIndex(PRIMARY),
            Command::OverrideParameters(good(&image(100))),
            with_source(UPGRADE),
        ]
    }

    #[test]
    fn starts_an_image_that_matches() {
        let commands = [
            Command::SetComponentIndex(PRIMARY),
            Command::OverrideParameters(good(&image(1))),
            Command::ImageMatch,
            Command::Invoke,
        ];
        let start = Setup::new().primary(CONTENT, &commands).unwrap().unwrap();
        assert_eq!(start.device(), 0);
        assert_eq!(start.offset(), PRIMARY_SLOT as u32 + 24);
    }

    #[test]
    fn a_component_has_to_be_set_and_to_exist() {
        let mut setup = Setup::new();
        for command in [
            Command::OverrideParameters(Parameters::default()),
            Command::ImageMatch,
            Command::Swap,
            Command::Invoke,
            Command::SetComponentIndex(2),
            Command::SetComponentIndex(u32::MAX),
        ] {
            setup.refuses(&[command], Error::CommandRefused);
            let result = setup.primary(CONTENT, &[command]);
            assert_eq!(result, Err(Error::CommandRefused), "{command:?}");
        }
    }

    #[test]
    fn a_match_needs_the_right_parameters() {
        let mut setup = Setup::new();
        let right = good(&image(1));
        let mut check = |content, parameters, expected| {
            let commands = [
                Command::SetComponentIndex(PRIMARY),
                Command::OverrideParameters(parameters),
                Command::ImageMatch,
            ];
            assert_eq!(setup.primary(content, &commands), expected);
        };
        check(CONTENT, right, Ok(None));
        let missing = Parameters {
            image_digest: None,
            ..right
        };
        check(CONTENT, missing, Err(Error::CommandRefused));
        let missing = Parameters {
            image_size: None,
            ..right
        };
        check(CONTENT, missing, Err(Error::CommandRefused));
        check(CONTENT, good(&image(100)), Err(Error::NotAuthenticated));

        // The metadata has a size that is signed, and the front end found
        // another.
        let longer = Parameters {
            image_size: Some(113),
            ..right
        };
        check(CONTENT, longer, Err(Error::NotAuthenticated));
        let content = Content {
            size: 113,
            ..CONTENT
        };
        check(content, right, Err(Error::NotAuthenticated));
        let content = Content {
            offset: 9,
            ..CONTENT
        };
        check(content, right, Err(Error::NotAuthenticated));
    }

    #[test]
    fn a_range_has_to_be_within_the_image() {
        let mut setup = Setup::new();
        for (offset, size, fits) in [
            (0, 128, true),
            (128, 0, true),
            (0, 129, false),
            (1, 128, false),
            (128, 1, false),
            (129, 0, false),
            (1, u32::MAX, false),
            (u32::MAX, 1, false),
            (u32::MAX, u32::MAX, false),
        ] {
            let content = Content {
                offset,
                size,
                start: 0,
            };
            let parameters = Parameters {
                image_size: Some(size),
                ..good(&image(1))
            };
            let commands = [
                Command::SetComponentIndex(PRIMARY),
                Command::OverrideParameters(parameters),
                Command::ImageMatch,
            ];
            let expected = if fits {
                Error::NotAuthenticated
            } else {
                Error::ImageBounds
            };
            assert_eq!(setup.primary(content, &commands), Err(expected));
        }
    }

    #[test]
    fn an_image_is_only_started_after_a_match() {
        let mut setup = Setup::new();
        let set = [
            Command::SetComponentIndex(PRIMARY),
            Command::OverrideParameters(good(&image(1))),
        ];
        let [index, parameters] = set;
        let mut check = |commands: &[Command]| {
            let result = setup.primary(CONTENT, commands);
            assert_eq!(result, Err(Error::CommandRefused), "{commands:?}");
        };
        check(&[index, parameters, Command::Invoke]);
        // The other component does not count, and there is nothing in it.
        let other = Command::SetComponentIndex(UPGRADE);
        check(&[
            index,
            parameters,
            Command::ImageMatch,
            other,
            Command::Invoke,
        ]);
        check(&[other, parameters, Command::ImageMatch]);

        // An image that is not in the primary slot is never started.
        let mut commands = before_swap();
        commands[3] = Command::Invoke;
        setup.refuses(&commands[..4], Error::CommandRefused);
        commands[3] = Command::SetComponentIndex(PRIMARY);
        commands[4] = Command::Invoke;
        setup.refuses(&commands[..5], Error::CommandRefused);
    }

    #[test]
    fn the_start_has_to_be_in_the_content() {
        let mut setup = Setup::new();
        let commands = [
            Command::SetComponentIndex(PRIMARY),
            Command::OverrideParameters(good(&image(1))),
            Command::ImageMatch,
            Command::Invoke,
        ];
        for (start, is_good) in [
            (0, false),
            (7, false),
            (8, true),
            (119, true),
            (120, false),
            (u32::MAX, false),
        ] {
            let result = setup.primary(Content { start, ..CONTENT }, &commands);
            if is_good {
                let offset = PRIMARY_SLOT as u32 + start;
                assert_eq!(result, Ok(Some(Start { device: 0, offset })));
            } else {
                assert_eq!(result, Err(Error::ImageBounds), "{start}");
            }
        }

        // Nothing is authenticated if there is no content.
        let empty = Content {
            offset: 0,
            size: 0,
            start: 0,
        };
        let mut commands = commands;
        commands[1] = Command::OverrideParameters(Parameters {
            image_digest: Some(digest(&[])),
            image_size: Some(0),
            source_component: None,
        });
        let result = setup.primary(empty, &commands);
        assert_eq!(result, Err(Error::ImageBounds));
    }

    #[test]
    fn a_swap_needs_a_match_on_its_source() {
        let mut setup = Setup::new();
        let [index, parameters, matches, primary, content, source] = before_swap();
        let swap = Command::Swap;
        let refused = Error::CommandRefused;
        setup.refuses(
            &[index, parameters, primary, content, source, swap],
            refused,
        );
        setup.refuses(
            &[index, parameters, matches, primary, content, swap],
            refused,
        );
        let itself = with_source(PRIMARY);
        setup.refuses(
            &[index, parameters, matches, primary, itself, swap],
            refused,
        );
        // The primary slot is always the destination.
        setup.refuses(&[index, parameters, matches, source, swap], refused);
        setup.refuses(&[index, parameters, matches, itself, swap], refused);
        // It has no whole image to match before the swap.
        setup.refuses(&[primary, content, matches], refused);

        let wrong = Command::OverrideParameters(good(&image(1)));
        setup.refuses(&[index, wrong, matches], Error::NotAuthenticated);

        // There is nothing to swap with when an image is only started.
        let old = Command::OverrideParameters(good(&image(1)));
        let commands = [primary, old, matches, source, swap];
        assert_eq!(setup.primary(CONTENT, &commands), Err(refused));
        assert_eq!(setup.flash.changes, 0);
    }

    #[test]
    fn a_swap_needs_every_page_to_match_the_table() {
        let mut commands = [Command::Swap; 7];
        commands[..6].copy_from_slice(&before_swap());
        // The digest does not cover these. They are in the last page of the
        // new image, and in each page of the old one. The last of those is
        // where the application copied it to.
        for at in [
            UPGRADE_SLOT + 2 * PAGE - 1,
            PRIMARY_SLOT,
            UPGRADE_SLOT + 2 * PAGE,
            UPGRADE_SLOT + 3 * PAGE - 1,
        ] {
            let mut setup = Setup::new();
            setup.flash.data[at] ^= 1;
            setup.refuses(&commands, Error::PageMismatch);
        }

        // Nothing depends on the page that is replaced first.
        let mut setup = Setup::new();
        setup.flash.data[PRIMARY_SLOT + 2 * PAGE - 1] ^= 1;
        assert_eq!(setup.install(&commands), (Ok(None), true));
        assert_eq!(setup.flash.data[PRIMARY_SLOT..][..2 * PAGE], image(100));
        assert_eq!(
            setup.flash.data[UPGRADE_SLOT + PAGE..][..2 * PAGE],
            image(1)
        );
    }

    /// What was found out before a swap does not count after it.
    #[test]
    fn a_swap_forgets_what_matched() {
        let mut commands = [Command::Swap; 10];
        commands[..6].copy_from_slice(&before_swap());
        let set = Command::SetComponentIndex;
        for (after, expected) in [
            (&[Command::Invoke][..], Err(Error::CommandRefused)),
            (&[Command::Swap], Err(Error::CommandRefused)),
            (
                &[set(UPGRADE), Command::ImageMatch],
                Err(Error::CommandRefused),
            ),
            (&[Command::ImageMatch], Ok(None)),
            (
                &[Command::ImageMatch, Command::Invoke],
                Ok(Some(Start {
                    device: 0,
                    offset: PRIMARY_SLOT as u32 + 24,
                })),
            ),
        ] {
            let mut setup = Setup::new();
            let end = 7 + after.len();
            commands[7..end].copy_from_slice(after);
            let result = setup.install(&commands[..end]);
            assert_eq!(result, (expected, true), "{after:?}");
            assert_eq!(
                setup.flash.data[PRIMARY_SLOT..][..2 * PAGE],
                image(100),
                "{after:?}"
            );
        }
    }

    /// The sequences that stand for the metadata of an image without any do
    /// what they are for.
    #[test]
    fn synthesized_sequences_are_accepted() {
        let mut setup = Setup::new();
        let mut run = |sequence: &[Sequence], image: &[u8]| {
            let mut commands = [Command::Invoke; 16];
            let mut count = 0;
            for &sequence in sequence {
                let mut synthesized = Synthesized::new(sequence, digest(&image[8..120]), 112);
                while let Some(command) = synthesized.next() {
                    commands[count] = command;
                    count += 1;
                }
            }
            if sequence[0] == Sequence::Install {
                let (result, has_swapped) = setup.install(&commands[..count]);
                assert!(has_swapped);
                result
            } else {
                setup.primary(CONTENT, &commands[..count])
            }
        };
        assert_eq!(run(&[Sequence::Install], &image(100)), Ok(None));
        assert_eq!(run(&[Sequence::Validate], &image(100)), Ok(None));
        let both = [Sequence::Validate, Sequence::Invoke];
        assert!(run(&both, &image(100)).unwrap().is_some());
        assert_eq!(run(&both, &image(1)), Err(Error::NotAuthenticated));
        assert_eq!(
            run(&[Sequence::Invoke], &image(100)),
            Err(Error::CommandRefused)
        );
    }
}
