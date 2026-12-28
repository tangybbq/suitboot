# Constrained C

suitboot's C is restricted to a subset organized the way a well-made Rust
program is, with some inspiration from Zig. The aim is C that is easier to
maintain, and that can be kept in parallel with a Rust implementation.

These rules will be refined as the two implementations develop. Change this
document when a rule changes, rather than letting the code drift from it.

## Rules

### No global data

There is no mutable global or `static` state, including function-local
`static` variables. State lives in a struct that the caller owns and passes
in. MCUboot largely follows this already, but keeps that state in a single
global.

The PSA Crypto API has global state of its own. The caller initializes it,
and the library never does.

### Data is organized into types

Each struct is a type in the Rust sense: it has one purpose, and a set of
functions that operate on it. Avoid a struct that collects everything, like
MCUboot's `boot_loader_state`.

### Every type has a strict lifetime

- Each type has an init function and a matching deinit, as in Zig.
- A value is not used before init succeeds, or after deinit.
- Each successful init is paired with exactly one deinit, on every path,
  including error paths.
- A value that refers to another must not outlive it.

In Rust these are the constructor, `Drop` and borrowing. In C they are
upheld by convention and review, so ownership should be plain from reading
the code.

### Resources are types

Anything that is opened and closed, such as a flash device, is represented
by a struct. Init opens it and deinit closes it. Operations that need the
resource take the struct as a parameter; they do not open it themselves.

### Fields are private

Only a type's own functions touch its fields. All other code uses
accessors, even for a simple read.

This relies on global inlining (LTO) to make accessors cheap. If that is
insufficient, it is an argument for promoting the Rust implementation, not
for reaching into the struct.

### Errors are returned

A function that can fail returns its error, and the caller passes it up.
`setjmp` and `longjmp` are not used, in the tests either. They would skip
the deinit calls on the way out.

The error is an enum with zero for success, and is the function's return
value. Any result goes through an out-parameter. The values correspond one
to one to the variants of the error type in Rust.

### The caller owns large buffers

A function that needs a large buffer takes one from its caller, along with
its size. The library has a query for the smallest size that works.

## Still to settle

The code had to do something about most of these. What it does is described
here, but has not been decided.

- **Enforcing privacy.** Without a heap, callers must know a type's size to
  allocate it, so its definition has to be visible in a header. Privacy is
  then a convention unless a naming rule or a lint checks it. So far, a
  comment marks the types that are only visible for this reason, and
  functions that are only for the library are in headers in `c/src`.
- **Moves.** Rust can move a value freely. A C struct that has been
  initialized in place may not be safe to copy, so we need a rule for when
  assignment is allowed. So far, a type that may be copied says so.
- **Plain values.** A type that is `Copy` in Rust has no deinit so far, as
  it owns nothing. Some only hold numbers, like the position of a page.
  Others refer to something that must outlive them, like the view of an
  image.
- **Failure in deinit.** Closing a resource can fail, but Rust's `Drop`
  cannot return an error. So far, two things can fail. Aborting a hash is
  ignored, as no result depends on it. Destroying a key is not a deinit,
  but part of checking a signature. If that fails, so does the check, even
  if the signature was good.
- **Configuration.** How far `#ifdef` is allowed, and how options
  correspond to Cargo features. So far, the page hash, the digests of
  images and the signature algorithms are macros that are 1 or 0. Only the
  modules for each use them. The image format and the level of rollback
  protection are selected by which files in `c/src/front_end` and
  `c/src/rollback` are built, without a macro.
- **Naming and language standard.** So far, the prefix is `sb_`, the
  suffixes are `_init` and `_deinit`, and the language is C11 without
  extensions. The table uses `sb_table_open`, to match Rust.
