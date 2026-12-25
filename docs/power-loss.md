# Power-loss recovery

This is a requirement on the design, above all on the swap algorithm and
the boot state format, and the simulator has to test it.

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
2. **The evidence can itself be unstable.** The operation that proves the
   previous one complete may be the one that was interrupted, so it may be
   seen on one boot and not on the next. Recovery must be correct either
   way.
3. **Evidence comes before destruction.** Suppose sector A is copied to B,
   then A is erased. If the start of that erase is the only evidence that
   the copy finished, an interrupted erase may go unnoticed, and recovery
   would repeat the copy from a damaged A. A separate record has to be
   written between the two. Until the erase starts, repeating the copy is
   safe.
4. **Recovery makes its evidence firm before continuing.** If that record
   was itself interrupted, it may be seen now and not after the next reset.
   Recovery must first complete an operation that establishes the same fact
   reliably, and only then erase A.
5. **Suspect flash is not reused as it is.** A location that reads as
   erased may have an interrupted write or erase behind it. It has to be
   erased again before it is written, or else skipped.
6. **Recovery can be interrupted too**, at any point and repeatedly, under
   the same rule.

## Hashes

A matching hash shows that the data read correctly this time. It does not
show that partly programmed cells will read the same way next time. A hash
is good for rejecting a torn or unwritten record. To rely on the data
afterwards, recovery also has to rewrite it or establish it some other way.

This bears on hash-based swap recovery, meaning recovery that works out how
far a swap got by hashing sector contents. It reads the very data that may
have been interrupted, so the rule may preclude it as the main mechanism.
Hashes would then be limited to checking the last operation. This is open.

## Simulator

The simulator has to be able to fail a design that breaks the rule.
MCUboot's `sim` cannot do this in general. It drops an interrupted erase
entirely. It either drops an interrupted write, or programs all but its
last byte, and the result always reads back the same.

suitboot's simulated flash needs to:

- interrupt any write or erase, including those made during recovery
- mark the affected range as unstable, so that each boot, and ideally each
  read, may see old, new, erased or mixed data, or a read error
- keep a range unstable until it has been erased by an erase that completes
- report a write to an unstable range as a failure
- report where unstable data was read, so that tests can check that this
  happens only in the check on the last operation

## Still to settle

- What evidence the swap records, and where. This needs to be designed
  together with the boot state format.
- How recovery makes evidence firm: a new record in a fresh location, an
  erase and rewrite, or something else. This decides how much spare space
  is needed for repeated resets.
- How the last operation is checked, given the limits of a hash above.
- Whether hash-based recovery has any role beyond that.
- How read errors from ECC are reported through the flash interface.
- What applies to memory that needs no erase, such as RRAM and MRAM.
