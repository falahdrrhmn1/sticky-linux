# Security audit

## Unsafe code

There is one `unsafe` block in the codebase: `src/store.rs:98`.

```rust
let rc = unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
```

Why it is sound:

- The file descriptor comes from an owned `std::fs::File` (`lock`) that stays alive
  for the whole call and for the lifetime of the `Store`.
- The flags are constant values (`LOCK_EX | LOCK_NB`) and no pointer is passed.
- The return value is checked; failures are converted to `StoreError::Locked`.
- `flock` does not retain the descriptor or any pointer after returning.
