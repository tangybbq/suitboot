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
use crate::image::{ImageView, check_pages};
use crate::layout::Layout;
use crate::marks::Mark;
use crate::pages::{Reading, Sizes};
use crate::prepare::Preparation;
use crate::replace;
use crate::rollback::Check;
use crate::swap::{Direction, Swap};
use crate::upgrade::Upgrade;

/// Where to start an image that was authenticated in this boot.
///
/// Only the entry point in [`boot`](crate::boot) gives one, so a bootloader that
/// starts nothing else never starts an image that was not authenticated. It no
/// longer means anything once the primary slot has changed.
#[derive(Debug, PartialEq, Eq)]
#[must_use = "this is the only way to find out what to start"]
pub struct Start {
    device: usize,
    offset: u32,
    #[cfg(feature = "rollback-counter")]
    counter_error: Option<Error>,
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

    /// Why the security counter of the device could not be raised to that of this image, if
    /// it should have been. Until that works, older images are still allowed.
    ///
    /// This is [`Error::Device`] if the counter of the image is above
    /// [`highest`](crate::counter::SecurityCounter::highest). It is not raised at all then,
    /// and never can be for this image. It is [`Error::NotAuthenticated`] if the flash gave
    /// another counter when that was checked again.
    #[cfg(feature = "rollback-counter")]
    pub fn counter_error(&self) -> Option<Error> {
        self.counter_error
    }

    #[cfg(feature = "rollback-counter")]
    pub(crate) fn with_counter_error(self, error: Error) -> Self {
        Start {
            counter_error: Some(error),
            ..self
        }
    }
}

/// How to begin a swap.
#[derive(Debug)]
pub(crate) enum Begin<'a> {
    /// Make the table, from two images that have not changed, and have these sizes.
    Prepare(&'a Layout, Sizes),
    /// Only copy the new image, which has this size in bytes. There is no old one to
    /// keep.
    Replace(u32),
    /// Go on from what the table shows, with this mark to record before the next
    /// page changes.
    Resume(Swap<'a>, Mark),
}

/// A swap that a command can do, and what goes with it.
#[derive(Debug)]
pub(crate) struct PendingSwap<'a> {
    upgrade: &'a Upgrade,
    begin: Begin<'a>,
    check: Check<'a>,
}

impl<'a> PendingSwap<'a> {
    /// The check says whether the image may be put in the primary slot.
    pub(crate) fn new(upgrade: &'a Upgrade, begin: Begin<'a>, check: Check<'a>) -> Self {
        PendingSwap {
            upgrade,
            begin,
            check,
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

/// The components that the commands are for. An index is always of one that
/// exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Selected {
    /// None has been set yet.
    Nothing,
    One(u32),
    All,
}

/// The state that the commands work on.
#[derive(Debug)]
pub(crate) struct Executor<'a> {
    /// Where the parts of the image are, whichever component it is in.
    content: Content,
    components: [Component<'a>; COMPONENTS],
    selected: Selected,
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
            selected: Selected::Nothing,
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

    /// Whether anything in flash may have changed that another boot could go on
    /// from.
    pub(crate) fn has_written(&self) -> bool {
        self.has_written
    }

    /// Whether the image was installed.
    pub(crate) fn has_swapped(&self) -> bool {
        self.has_swapped
    }

    /// The image that the commands are about, wherever it is now. Only one
    /// component has it: before a swap that is the one to install, and after it
    /// the primary slot. There is none if a swap failed.
    pub(crate) fn image(&self) -> Option<ImageView<'a>> {
        self.components.iter().find_map(|component| component.image)
    }

    /// The image of the current component, if it is known to match. If all of
    /// them are selected, none counts.
    pub(crate) fn matched(&self) -> Option<ImageView<'a>> {
        let Selected::One(index) = self.selected else {
            return None;
        };
        let component = &self.components[index as usize];
        component.image.filter(|_| component.matches)
    }

    /// The current component. There has to be exactly one.
    fn current(&mut self) -> Result<&mut Component<'a>, Error> {
        match self.selected {
            Selected::One(index) => Ok(&mut self.components[index as usize]),
            Selected::Nothing | Selected::All => Err(Error::CommandRefused),
        }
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
            Command::SetAllComponents => self.selected = Selected::All,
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
        self.selected = Selected::One(index);
        Ok(())
    }

    fn override_parameters(&mut self, new: &Parameters) -> Result<(), Error> {
        if self.selected == Selected::All {
            for component in &mut self.components {
                component.parameters.set(new);
            }
        } else {
            self.current()?.parameters.set(new);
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
        if self.selected != Selected::One(PRIMARY) || source != Some(UPGRADE) {
            return Err(Error::CommandRefused);
        }
        let source = &self.components[UPGRADE as usize];
        let (true, Some(image)) = (source.matches, source.image) else {
            return Err(Error::CommandRefused);
        };
        let pending = self.pending.take().ok_or(Error::CommandRefused)?;
        pending.check.run(devices, &image)?;
        let upgrade = pending.upgrade;
        // Before anything is written, find whatever could stop the swap later.
        match pending.begin {
            Begin::Prepare(layout, sizes) => {
                let pages = image.pages();
                let left = Preparation::find(devices, layout, pages, upgrade, &sizes, buffer)?;
                self.forget_matches();
                // The table is made from the pages as they are, so there is no
                // need to compare them with it.
                let can_be_replaced = left.can_be_replaced();
                let result = left.run(devices, layout, upgrade, buffer);
                // Neither image has changed yet. If what was written is wrong,
                // or cannot be, and there is no erase, then another boot could do
                // no better. The request has to end, or it would be under way for
                // ever, and the application could not clean up.
                self.has_written = can_be_replaced || !matches!(result, Err(Error::PageMismatch));
                let table = result?;
                Swap::whole(devices, &table, Direction::Install)?.run(devices, buffer)?;
            }
            Begin::Replace(size) => {
                let pages = image.pages();
                replace::check(devices, pages, size, buffer)?;
                self.forget_matches();
                replace::run(devices, pages, upgrade, size, buffer)?;
            }
            Begin::Resume(swap, mark) => {
                check_pages(devices, swap.table(), &swap.progress(), buffer)?;
                self.forget_matches();
                upgrade.write(devices, mark, buffer)?;
                swap.run(devices, buffer)?;
            }
        }
        self.has_swapped = true;
        // The source is now the other image, which has metadata of its own, so
        // there is nothing to compare it with.
        let primary = ImageView::primary(image.pages(), Reading::Stable);
        self.components[PRIMARY as usize].image = Some(primary);
        Ok(())
    }

    /// Note that flash is about to change, so nothing that was found out about
    /// either image still counts.
    fn forget_matches(&mut self) {
        self.has_written = true;
        for component in &mut self.components {
            component.image = None;
            component.matches = false;
        }
    }

    fn invoke(&mut self) -> Result<Start, Error> {
        // Only the primary slot is ever started.
        if self.selected != Selected::One(PRIMARY) {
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
            #[cfg(feature = "rollback-counter")]
            counter_error: None,
        })
    }
}

#[cfg(all(test, feature = "digest-sha256"))]
mod tests;
