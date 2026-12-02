# ADR-0009: Third-party API keys in an open-source app

- **Status:** Accepted
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-03 (design approval)

## Context
The owner asked whether OSS users must bring their own keys since bundled keys are public.

## Decision
- No keys in the repository.
- Official release builds: project keys (TMDB, Fanart.tv project key, OpenSubtitles API key) injected at compile time from CI secrets (`option_env!`). The project accounts are registered by the owner.
- Source/dev builds: keys from a git-ignored `.env` loaded by `xtask`; missing keys disable only the affected feature with a clear message.
- Every key overridable in Settings; user-scoped credentials (Fanart.tv personal key, MDBList account via OAuth PKCE or API key, OpenSubtitles login) are entered by the user and stored in the OS keychain.

Owner confirmed this mix on 2026-12-01: project keys for TMDB, Fanart.tv and OpenSubtitles; each user's own MDBList account.

Operating rules **[Call]**:
- Only tagged release builds embed project keys; they come from the protected `release` environment ([ADR-0030](0030-supply-chain-and-release-engineering.md)). Other CI artefacts and plain `cargo run` builds have no keys.
- A leaked or abused key is revoked at the provider, replaced in the CI secrets and shipped in a patch release; users can override it in Settings meanwhile.

## Consequences
- Official builds work out of the box; forks don't silently share the project's quota.
- Keys in binaries are extractable; accepted (common practice for OSS media software).

## Alternatives considered
- Bring-your-own-key only: rejected — poor first-run experience.
- Proxy server holding keys: rejected for now — hosting cost, privacy and availability burden.
