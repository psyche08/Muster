---
paths: *.swift
---
- Force unwrap, force cast and `try!` on values from input, network, storage
  or decoding; `try?` that hides a failure the caller must know about.
- Retain cycles through stored closures, timers, observers and Combine
  subscriptions; `unowned` where the object can already be gone.
- `@unchecked Sendable` and `nonisolated(unsafe)` without a stated invariant;
  actor state read, awaited on and then written as if nothing changed between.
- Continuations that can resume twice or never; tasks that outlive their owner
  or ignore cancellation; a lock or a semaphore wait across `await`.
- Slow synchronous work on the main actor; UI state changed off it.
- SwiftUI: reference state created again on each render, unstable identities
  in `ForEach`, side effects in `body`, and old results that overwrite newer
  ones when `.task(id:)` is missing.
- C and Objective-C pointers used after the closure that lends them returned;
  bridged objects with the wrong ownership.
- Tokens and personal data in logs, `UserDefaults` or files; web view messages
  and deep links acted on without validation.
- APIs newer than the deployment target without an availability check;
  user-visible strings without localization where the project localizes.
