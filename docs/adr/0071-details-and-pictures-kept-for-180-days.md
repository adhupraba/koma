# ADR-0071: Details and pictures of other services are kept for at most 180 days

- **Status:** Accepted (2026-12-29)
- **Date:** 2026-12-29
- **Proposed by:** Claude · **Approval:** Claude, under the project owner's delegation of 2026-12-28; not a choice the
  owner made
- **Refines:** [ADR-0027](0027-data-lifecycle.md) and [ADR-0029](0029-network-tls-and-credentials.md)

## Context

The [step 11 design](../superpowers/specs/2026-12-28-step11-app-integration-design.md#44-artwork) keeps the files of
artwork "without a time limit", in a store of 1 GiB. TMDB's terms forbid to "Cache, for longer than 6 months, any
information obtained through or from TMDB or the TMDB APIs", and a licence that ends requires deleting all of its
content ([terms](https://www.themoviedb.org/api-terms-of-use), section 1, last changed 2023-10-20, read 2026-12-29).
The shortest six months have 181 days. Whether Fanart.tv limits how long its pictures are kept is not checked
**[Verify]** (V-122), so the same times are used for it. The terms do not concern the user's own files.

## Decision

1. **At most 180 days.** Details and pictures of a provider are fetched again after 150 days, and after 7 days when the
   overview or the poster (of an episode the still) is missing, or the release is less than 30 days ago or in the
   future. Nothing that a provider said is kept longer than 180 days. A picture from the network ends in the store
   after 180 days.
2. **The store is the disk cache of `koma-net`**, in the folder `artwork` of the cache folder, with 2 GiB. There is no
   second kind of store. Past the limit, what was read longest ago goes first, until nine tenths are left.
3. **The database holds the name of a file of the store**: the SHA-256 of the address for a picture from the network,
   and of the stored bytes for a picture of the user.
4. **A picture that was evicted or cleared comes back** through the enrichment job of its item.
5. **A provider that cannot be reached makes nothing poorer.** The local part (NFO file and local pictures) is saved
   when nothing was saved before or the old details have reached 180 days, and the job stays in the queue. Otherwise the
   old details stay.
6. **A source that is away makes its job wait.** For a title without a match it waits without end, because it has only
   its files. A matched one waits until its details are 180 days old; then what the provider says is saved.
7. **A time that lies more than a day in the future counts as expired**, for details and for entries of the cache. A
   clock that was once wrong would otherwise keep them for years.

The times are constants of `koma-core` (`details`). A [picture store](../../crates/koma-artwork/README.md) and the cache
under it implement decision 1 for pictures, decisions 2 and 3, and decision 7 for entries of the cache. The job that
does the rest is not built yet (step 11, pull requests 5c and 6).

## Consequences

- A computer that is offline for more than 180 days shows only local details. "Permanent" in the specification means
  "longer than the network cache".
- The user's own pictures and NFO texts have no time limit.
- The 180 days hold only while Koma runs. An expired entry goes when it is read, or with `DiskCache::sweep`; old details
  are fetched again when their job is queued. `koma-app` has to queue old details and then sweep, the first time five
  minutes after the start **[Call]** and then once a day (step 11, pull request 7). Until then nothing is fetched by the
  app at all.
- With a clock that is far in the past, every entry that has an end looks as if it came from the future and counts as
  expired: `sweep` then empties the caches, and reading an entry removes it. The user's own pictures, which have no end,
  stay. All details count as old too, and where the provider cannot be reached, only the local ones are saved in their
  place. This is why both calls wait: a computer may set its clock only after it has started. A clock that stays wrong
  for longer than that still has these effects.
- A picture that is used again because loading it failed keeps the time at which it was loaded, so it can end before the
  details that name it. It then comes back as in decision 4.
- TMDB ids stay as parts of keys in `library.db` and `user.db`. In `user.db` they stay without an end, because watched
  marks, favourites and collections belong to them: after 180 days offline, or when a film leaves the library and comes
  back, the user's own history would otherwise be gone. A key holds a kind and numbers, and no text, picture or rating
  of TMDB. The terms speak of "any information" and make no exception for ids, so this is our reading **[Call]**.

## Alternatives

- **Keep for ever.** Against the terms.
- **Delete after six months without fetching again first.** Pages would lose their pictures and texts while the network
  is there.
- **A store of its own.** The disk cache already names files by SHA-256, writes them so that no half file stays, and
  has a limit with eviction.
