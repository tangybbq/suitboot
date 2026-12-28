// SPDX-License-Identifier: Apache-2.0

//! What only the image formats with signatures have.

use super::*;
use crate::ffi::psa;
use crate::trust::TrustAnchor;

/// `struct sb_front_end`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct RawFrontEnd {
    /// A union with what each format keeps. Only C looks into it.
    pub(super) metadata: [u64; 7],
    pub(super) content: Content,
    pub(super) size: u32,
}

unsafe extern "C" {
    fn sim_open(
        devices: *mut c::sb_flash,
        layout: *const c::sb_layout,
        buffer: *mut c::sb_buffer,
        anchors: *const c::sb_trust_anchor,
        count: usize,
        front_end: *mut RawFrontEnd,
    ) -> c::sb_error;
    fn sim_commands(
        devices: *const c::sb_flash,
        layout: *const c::sb_layout,
        buffer: *const c::sb_buffer,
        front_end: *const RawFrontEnd,
        sequence: u32,
        commands: *mut RawCommand,
        room: usize,
        count: *mut usize,
    ) -> c::sb_error;
    fn sb_p256_signature_from_der(raw: *mut u8, der: *const u8, len: usize) -> bool;
    fn sb_public_key_verifies(
        key: *const c::sb_public_key,
        digest: *const c::sb_digest,
        signature: *const u8,
        len: usize,
        verified: *mut bool,
    ) -> c::sb_error;
    fn sb_public_key_verifies_raw(
        key: *const c::sb_public_key,
        digest: *const c::sb_digest,
        signature: *const u8,
        len: usize,
        verified: *mut bool,
    ) -> c::sb_error;
}

/// A trust anchor that C made.
pub struct AnchorInC {
    pub(in crate::ffi) anchor: c::sb_trust_anchor,
}

impl AnchorInC {
    /// Have C read the key in this SPKI structure. See [`new`](Self::new).
    #[cfg(feature = "front-end-mcuboot")]
    pub fn from_spki(der: &[u8]) -> Result<Option<Self>, Error> {
        Self::new(&TrustAnchor { spki: der.to_vec() })
    }

    /// Have C make one. It is `None` if C says that it is not valid.
    pub fn new(from: &TrustAnchor) -> Result<Option<Self>, Error> {
        // What was there before must not matter.
        let key = c::sb_public_key {
            algorithm: 1,
            ecdsa_p256: [4; 65],
        };
        let key_id = c::sb_digest {
            function: 1,
            sha256: [0; 32],
        };
        #[cfg(feature = "front-end-mcuboot")]
        let mut anchor = c::sb_trust_anchor { key, hash: key_id };
        #[cfg(not(feature = "front-end-mcuboot"))]
        let mut anchor = c::sb_trust_anchor {
            key,
            key_id,
            header_size: 64,
        };
        let mut valid = true;
        // For a sanitizer, this has just the right size.
        let der = from.spki.clone().into_boxed_slice();
        psa::start_call();
        // SAFETY: the pointer is valid for the length, and the others are to
        // somewhere for the results.
        let result = result_from_c(unsafe {
            c::sb_trust_anchor_from_spki(
                &mut anchor,
                der.as_ptr(),
                der.len(),
                #[cfg(not(feature = "front-end-mcuboot"))]
                from.header_size,
                &mut valid,
            )
        });
        psa::check_call();
        let anchor = AnchorInC { anchor };
        if result.is_err() || !valid {
            assert!(!valid, "it failed, but is valid");
            let is_empty = anchor.anchor.key.algorithm == 0 && anchor.raw_key_id().function == 0;
            assert!(is_empty, "there is something to trust");
        }
        result.map(|()| valid.then_some(anchor))
    }

    fn raw_key_id(&self) -> &c::sb_digest {
        #[cfg(feature = "front-end-mcuboot")]
        return &self.anchor.hash;
        #[cfg(not(feature = "front-end-mcuboot"))]
        return &self.anchor.key_id;
    }

    /// What an image has to have to select it.
    pub fn key_id(&self) -> Digest {
        assert_eq!(self.raw_key_id().function, 1);
        Digest::Sha256(self.raw_key_id().sha256)
    }

    /// Whether the key made this signature, which is in DER, or raw.
    pub fn verifies(&self, digest: &Digest, signature: &[u8], is_raw: bool) -> Result<bool, Error> {
        let Digest::Sha256(sha256) = *digest;
        let digest = c::sb_digest {
            function: 1,
            sha256,
        };
        // For a sanitizer, this has just the right size.
        let signature = signature.to_vec().into_boxed_slice();
        let verify = if is_raw {
            sb_public_key_verifies_raw
        } else {
            sb_public_key_verifies
        };
        let mut verified = true;
        psa::start_call();
        // SAFETY: the key is initialized, and the signature is valid for its
        // length. The others are values with the right types.
        let result = result_from_c(unsafe {
            verify(
                &self.anchor.key,
                &digest,
                signature.as_ptr(),
                signature.len(),
                &mut verified,
            )
        });
        psa::check_call();
        assert!(result.is_ok() || !verified, "it failed, but is verified");
        result.map(|()| verified)
    }
}

impl Drop for AnchorInC {
    fn drop(&mut self) {
        // SAFETY: it is initialized, and not used again. If it is not valid, there is
        // nothing in it.
        unsafe { c::sb_trust_anchor_deinit(&mut self.anchor) };
    }
}

/// An image that the front end in C accepted.
#[derive(Clone, Debug)]
pub struct Opened {
    /// Where the parts of it are.
    pub content: Content,
    /// How much of the slot it takes.
    pub size: u32,
    front_end: RawFrontEnd,
}

/// Have the front end in C open the image in the primary slot. This does not
/// compare it with its digest.
pub fn open(
    devices: &mut [&mut dyn Flash],
    slots: &Slots,
    anchors: &[&AnchorInC],
    buffer: &mut [u8],
) -> Result<Opened, Error> {
    let anchors: Vec<_> = anchors.iter().map(|anchor| anchor.anchor).collect();
    let mut front_end = RawFrontEnd::default();
    // SAFETY: the devices are those of the layout, which is initialized, as are
    // the buffer and the anchors.
    let value = CCode::with_buffer(devices, slots, buffer, |array, layout, buffer| unsafe {
        sim_open(
            array,
            layout,
            buffer,
            anchors.as_ptr(),
            anchors.len(),
            &mut front_end,
        )
    })?;
    result_from_c(value)?;
    Ok(Opened {
        content: front_end.content,
        size: front_end.size,
        front_end,
    })
}

impl Opened {
    /// The commands that C gives for a sequence of this image, which has to be in the
    /// primary slot. If it finds a mistake, these are the ones before that.
    pub fn sequence(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        buffer: &mut [u8],
        sequence: Sequence,
    ) -> (Vec<Command>, Result<(), Error>) {
        // This is more than there is room for in the images of the tests.
        let mut commands = vec![RawCommand::default(); 1024];
        let mut count = 0;
        // SAFETY: the devices are those of the layout, which is initialized, as are
        // the buffer and the front end. There is room for as many commands as this
        // says.
        let value = CCode::with_buffer(devices, slots, buffer, |array, layout, buffer| unsafe {
            sim_commands(
                array,
                layout,
                buffer,
                &self.front_end,
                sequence.to_c(),
                commands.as_mut_ptr(),
                commands.len(),
                &mut count,
            )
        });
        let commands = commands[..count].iter().map(Command::from_c).collect();
        (commands, value.and_then(result_from_c))
    }
}

/// Have C convert a signature from DER to r and s. The result is `None` if it
/// refuses it.
pub fn signature_from_der(der: &[u8]) -> Option<[u8; 64]> {
    // This is a separate allocation of just the right size, so that a
    // sanitizer sees a read that is outside of it.
    let der = der.to_vec().into_boxed_slice();
    let mut raw = [0; 64];
    // SAFETY: both pointers are valid for the lengths that C uses.
    unsafe { sb_p256_signature_from_der(raw.as_mut_ptr(), der.as_ptr(), der.len()) }.then_some(raw)
}
