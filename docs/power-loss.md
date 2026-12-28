# Power-loss recovery

This is a requirement on the design, above all on the swap algorithm and
the boot state format, and the simulator has to test it.

Recovering from a single power loss, at any point, is a firm requirement.
Recovering from further losses during recovery itself is highly desired.

The current design for the swap is in [swap.md](swap.md).

## The rule

As far as possible, recovery must not depend on a value read from flash
that was being written or erased when power was lost.

- **A later operation is the evidence.** A write or erase is known to be
  complete only by evidence that the next write or erase had started.
  Reading back the expected data is not evidence.
- **The last operation is the exception.** Nothing follows it, so some
  value always has to be checked. That check is kept to one well-defined
  place, and is designed to be robust, for example by using a hash.

The reason is that an interrupted operation can leave cells only partly
programmed or erased. They may read as the expected value now and as
something else later. Flash with ECC may instead return a read error.

## Consequences

These follow from the rule. They are the working basis for the swap design,
and should be challenged as it is worked out.

1. **Operations are strictly ordered.** Each one completes before the next
   starts, including any driver or controller buffering. Otherwise the next
   one starting proves nothing.
2. **Erase and write are usually one operation.** Recovery treats erasing a
   location and writing its new contents as a unit. If any part of it was
   interrupted, the whole unit is restarted from the erase. This also means
   that flash that merely reads as erased is never trusted. The exception
   is an interrupted write on flash that can be written again, described
   [below](#writing-again-without-an-erase).
3. **Recovery usually redoes the previous operation.** The evidence that an
   operation completed is the start of the next, which may itself be the
   one that was interrupted. That evidence may be seen on one boot and not
   on the next, so without it the earlier operation is redone rather than
   assumed. Redoing it must then be safe.
4. **An operation should not damage the inputs of the one before it.** This
   is the simplest way to make redoing safe.
5. **No A, B, A sequences.** Using location A, then B, then changing A
   breaks the previous point. For example, if A is copied to B and then A
   is erased, an interrupted erase may go unnoticed, and recovery would
   redo the copy from a damaged A. Such a sequence is not allowed without a
   specific argument for why it is safe. The likely form of one is a
   separate record between the copy and the erase, giving A, B, record, A.
6. **Evidence is firm before anything depends on it.** In that sequence, a
   record that was interrupted may be seen now and not after the next
   reset. Recovery must redo it before erasing A.
7. **Recovery can be interrupted too**, at any point and repeatedly, under
   the same rules.
8. **The application can be interrupted too.** Flash that it may have
   written to can look right and be unstable, although the bootloader never
   lost power. This is why a revert writes the [end of a longer old
   image](swap.md#repairing-the-end-of-a-longer-old-image) again without
   looking at it.

Swapping two slots in place inherently returns to locations it has already
used, so points 4 and 5 are broken at every step of the swap. Hash swap
does this without a record, so point 6 does not hold for it either.
[swap.md](swap.md) gives the argument for why that is safe, and the
assumption it needs to survive more than one loss.

Points 2 and 6 constrain how records are stored. Several records that share
an erase sector cannot be restarted one at a time, because the erase would
destroy the earlier ones, unless the flash allows them to be written again.

## Writing again without an erase

NOR flash generally allows the same data to be written again without an
erase, though often only a limited number of times. After an interrupted
write, writing the same data again makes it stable, once that write
completes. This does not help after an interrupted erase, which has to be
erased again. Paged flash generally does not allow it at all.

The code cannot detect how many times a location has been written. If the
same write is interrupted repeatedly, it can exceed the device's limit.
This is an accepted limitation, and it only arises with several losses.

The limits are rarely documented, and cannot be found by testing. We assume
that flash that is not paged allows one repeat, and that paged flash allows
none. We also assume that a device makes some progress between losses, so
that the same write is not interrupted over and over.

## Hashes

A matching hash shows that the data read correctly this time. It does not
show that partly programmed cells will read the same way next time. A hash
is good for rejecting a torn or unwritten record. To rely on the data
afterwards, recovery also has to rewrite it or establish it some other way.

Hash swap uses hashes to work out how far a swap got, so it does read data
that may have been interrupted. It limits the risk by redoing the last
operation that is known to have started, even if it appears complete.

To survive further losses, it also assumes that interrupted flash keeps
reading the same way after a restart, until the upgrade finishes. Anything
that might have been interrupted must still be rewritten before then. See
[swap.md](swap.md).

## Reading unstable flash

Code that has to read possibly interrupted flash says so explicitly. The
flash interface has a separate read operation for this, distinct from the
normal one, in both C and Rust:

- **Normal read.** The caller claims that the data is stable. The simulator
  rejects it, failing the test, if any of the range is unstable. This
  applies even if the data happens to read correctly.
- **Unstable read**, called `read_unstable`. The caller accepts that the
  data may be wrong, may differ next time, or may give a read error. The
  simulator allows it.

There is also a check for whether a range looks erased. It accepts unstable
flash in the same way. After an interruption its answer can change with the
next reset, and can disagree with what a read gives.

An ECC failure is reported as its own error, separate from a power loss.
Recovery treats it as a page with bad contents.

Every use of the unstable read is then easy to find and review, and there
should be very few. For hash swap, they are the scan that finds how far the
swap got, the source of an operation being redone, the hash table, and the
state marks.
After further losses, the sources of later operations may be unstable as
well, so each one is read this way and checked against its hash.

## Simulator

The simulator has to be able to fail a design that breaks the rule.
MCUboot's `sim` cannot do this in general. It drops an interrupted erase
entirely. It either drops an interrupted write, or programs all but its
last byte, and the result always reads back the same.

suitboot's simulated flash needs to:

- interrupt any write or erase, including those made during recovery
- mark the affected range as unstable, so that each boot may see old, new,
  erased or mixed data, or a read error
- have a mode for the assumption in swap.md, where the first value read
  after a restart stays the same until the upgrade finishes. A single loss
  is tested without it, and further losses with it.
- report any page still unstable when the upgrade finishes, even if it
  reads correctly
- keep a range unstable until an erase of it completes, or until an
  interrupted write of it is repeated and completes
- limit writing again without an erase, as a parameter of the device. NOR
  generally allows the same data to be written again, often only a limited
  number of times, including after an interrupted write. Paged flash
  generally needs an erase first. Different data is always rejected, as is
  any write after an interrupted erase.
- avoid exceeding that limit through repeated interruptions, when testing
  several losses, since the code cannot detect it
- reject a normal read of an unstable range, and allow an unstable read, as
  described above

## Formal verification

We will consider formally verifying the swap and its recovery, perhaps in
Lean, so that confidence in them does not rest on testing alone. Testing
can only sample the combinations of interruption points, repeated resets
and unstable values. A proof could cover all of them.

The rules above are meant to be precise enough to become such a model: a
sequence of operations, an interruption at any point, and unstable reads
that may return anything. The main property to prove is that, after a
single interruption at any point, recovery ends with both images intact and
in the intended slots, and with no page left unstable. The same should be
shown for further interruptions under the assumption in swap.md.

Keeping this possible favors a swap whose sequence of steps is simple, and
separate from the code that performs the flash operations.

## Still to settle

- Whether to use formal verification, with which tool, and how the model is
  tied to the C and Rust code.
- How the rules apply to memory that needs no erase, such as RRAM and MRAM.
  Its erase does nothing, so it cannot make an interrupted write stable.
  Only another write can, and that may be of any data.
