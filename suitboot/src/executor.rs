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
    /// What to record before the first page changes.
    mark: Mark,
}

impl<'a> PendingSwap<'a> {
    pub(crate) fn new(upgrade: &'a Upgrade, swap: Swap<'a>, mark: Mark) -> Self {
        PendingSwap {
            upgrade,
            swap,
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
        let progress = pending.swap.progress();
        check_pages(devices, pending.swap.table(), &progress, buffer)?;

        // From here on, nothing that was found out about either still counts.
        self.has_written = true;
        for component in &mut self.components {
            component.image = None;
            component.matches = false;
        }
        pending.upgrade.write(devices, pending.mark, buffer)?;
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

#[cfg(all(test, feature = "digest-sha256"))]
mod tests;
