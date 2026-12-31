# Third-party services

Facts below were checked on 2026-12-01 (web search; mostly secondary sources where noted). **Re-verify
each provider's current terms and limits when implementing it** and update this page.

| Service | Used for | Key model in Koma | Terms / notes |
|---|---|---|---|
| **TMDB** | Movie/TV/episode metadata, people, images (posters, backdrops, logos, stills, profiles), TMDB rating | Project key injected into official builds; user override in Settings | Must display an approved TMDB logo, less prominent than Koma's own mark, and the notice "This product uses the TMDB API but is not endorsed or certified by TMDB" in About/Credits. Commercial use needs a separate written agreement — Koma is free/MIT; revisit if that ever changes. |
| **Fanart.tv** | Clear logos, clearart, extra backdrops | Project API key (mandatory on every call) in official builds; optional **personal** key (sent as `client_key`) entered by the user | Without a personal key only images approved > 7 days ago are returned; with one, > 48 hours (secondary sources). |
| **OpenSubtitles** (REST API, `https://api.opensubtitles.com/api/v1`) | Subtitle search & download ("Get More…") | Project API key (`Api-Key` header) in official builds; user logs in with their own account (JWT) for higher quotas | A descriptive `User-Agent` (e.g. "Koma v0.1") is required. Download is two-step: `POST /download` (consumes quota) → temporary link. Quota numbers differ between sources — read them from API responses, never hard-code. |
| **MDBList** | IMDb, Rotten Tomatoes (critics, audience), Metacritic, Letterboxd, Trakt, TMDB, MyAnimeList, RogerEbert ratings + blended score | **Each user connects their own MDBList account** — OAuth 2.0 *Public PKCE* (recommended by MDBList for desktop/open-source apps; no client secret; Koma registers one public client at mdblist.com/developer) or a pasted personal API key | Verified 2026-12-01 from the [API docs](https://api.mdblist.com/docs/) and its OpenAPI schema (`https://api.mdblist.com/schema/?format=json`) — see section below. Terms of use (attribution, caching) are not stated in the API docs **[Verify]**. Without a connected account Koma shows the TMDB rating only. |
| **TVDB** | Alternative TV episode ordering | Later, optional | Licence/key model to be checked when implemented. |
| **Trakt** | Scrobbling, watch history sync | Later (deprioritised by owner) | OAuth device flow when implemented. |
| **IntroDB.app / TheIntroDB.org** | Intro/credit markers for "skip intro" | Phase 3 | Terms, API and licence **[Verify]**. |
| **Plex / Emby / Jellyfin** | Media-server libraries (ADR-0021) | Phase 2; user signs in to their own server/account | Plex account/API terms **[Verify]**; Jellyfin/Emby use the server's own API. |
| **NFO files** | Local metadata (Kodi-style) | n/a | Read when present; highest match priority. |

## MDBList API details (verified 2026-12-01)
- **Auth:** `?apikey=<key>` query parameter, or `Authorization: Bearer <token>` (OAuth 2.0). Public PKCE: S256, no
  client secret, access tokens valid 30 days, renewable with a refresh token. OAuth endpoints:
  `https://mdblist.com/oauth/authorize/`, `https://api.mdblist.com/oauth/token/` (trailing slash required).
- **Limits (per account, shared by all its keys and OAuth apps):** free tier **1,000 requests/day**, reset
  00:00 UTC; higher with supporter tiers; plus at most 1,000 reads / 300 writes per fixed 5-minute window.
  Headers `X-RateLimit-Limit`, `X-RateLimit-Remaining`, `X-RateLimit-Reset`; `429` + `Retry-After` when exceeded.
  Because limits are per account, a shared project account would be exhausted quickly — hence per-user accounts.
- **Lookup:** `GET /{media_provider}/{media_type}/{media_id}/` with `media_provider` ∈ imdb, tmdb, trakt, tvdb, mal,
  mdblist and `media_type` ∈ movie, show, any; response includes `ratings` (array) and `score`.
- **Batch:** `POST /{media_provider}/{media_type}/` with `ids` (≤ 200 per request; counts as a read).
- **Single-source ratings:** `POST /rating/{media_type}/{return_rating}` where `return_rating` ∈ audience, imdb,
  letterboxd, mal, metacritic, rogerebert, score, score_average, tmdb, tomatoes, trakt. (`tomatoes` = Rotten
  Tomatoes critics and `audience` = audience score — inferred from names **[Verify]**.)
- Koma batches lookups for items on screen, caches results with a TTL, and honours the rate-limit headers.

## Key strategy at a glance (hybrid model — confirmed by the owner 2026-12-01)
| Service | Release builds ship | User may | Why |
|---|---|---|---|
| TMDB | project key | override with own key | free for non-commercial use; works out of the box |
| Fanart.tv | project key (mandatory app identifier) | add a personal key (fresher images) | service designed for project + personal keys |
| OpenSubtitles | project API key | log in with own account (higher download quota) | search works out of the box; quota is per user |
| MDBList | nothing (public OAuth client ID only) | connect own account (required for IMDb/RT/Metacritic ratings) | 1,000 requests/day limit is per account |

## Key handling ([ADR-0009](../adr/0009-api-keys.md))
- Never commit keys. `.env` is git-ignored; `.env.example` lists variable names only.
- Build-time: `option_env!("KOMA_TMDB_API_KEY")`, `KOMA_FANART_PROJECT_KEY`, `KOMA_OPENSUBTITLES_API_KEY`
  (names final when implemented); CI provides them as secrets for release builds.
- Runtime: user-entered keys and account tokens are stored in the OS credential store, with a session-only
  fallback when none exists ([ADR-0029](../adr/0029-network-tls-and-credentials.md)); Settings shows whether a
  built-in or user key is active.
- Only tagged release builds embed project keys; a leaked key is revoked, replaced and shipped in a patch release
  ([ADR-0009](../adr/0009-api-keys.md)).
- Missing keys disable only the affected feature, with a clear message — the app must work fully for
  local playback with no keys at all.

## Trademarks
Third-party names (TMDB, IMDb, Rotten Tomatoes, Metacritic, Dolby Vision, Dolby Atmos, DTS, Plex, …) are
used factually. Logos appear only where the trademark holder's terms permit (TMDB approved logos); otherwise text.

## TMDB: how long, and how often (checked 2026-12-29)
- **Caching:** the [terms](https://www.themoviedb.org/api-terms-of-use) (last changed 2023-10-20) forbid to "Cache, for
  longer than 6 months, any information obtained through or from TMDB or the TMDB APIs". Koma keeps at most 180 days
  ([ADR-0071](../adr/0071-details-and-pictures-kept-for-180-days.md)).
- **Rate limit:** the [documentation](https://developer.themoviedb.org/docs/rate-limiting) gives about 40 requests a
  second, which can change at any time, and asks to respect a `429`. Koma's pause of 25 ms between requests to TMDB is
  exactly 40 a second and leaves nothing spare; what protects it is that it waits after a `429` as `Retry-After` says,
  at most one minute.
- **Fanart.tv:** its terms about keeping pictures are not checked **[Verify]** (V-122).

## NFO files and the match
An NFO file beside a video decides the match before any search (decision D14 of the
[enrichment plan](../superpowers/plans/2026-12-29-phase1-step11-5-enrichment.md)), in this order:

1. its TMDB id, once TMDB has answered for it;
2. else its IMDb id, or for a show without one its TheTVDB id, through TMDB's
   [`/find`](https://developer.themoviedb.org/reference/find-by-id), if that gives exactly one title of the kind;
3. else a search for its title and year, and when that finds nothing certain, for those of the file name.

What the user chose stays above the file. [`koma-metadata`](../../crates/koma-metadata/README.md) does steps 1 and 2 and
reads the title and year. The search of step 3 belongs to the matching job, which does not read NFO files yet.

## Network etiquette
Per-provider rate limiters and retry with backoff (`koma-net`); responses cached on disk with provider-
appropriate TTLs; images fetched at the size actually displayed; HTTPS only, with the OS certificate verifier
([ADR-0029](../adr/0029-network-tls-and-credentials.md)). What each service receives and how to turn it off:
[privacy statement](../privacy.md); offline mode stops all of these requests.

## When requests go out (step 11, 2026-12-31)
- **Before the first-start notice is closed:** `koma-app` starts offline (`Online` keeps `OfflineFlag` enabled until
  settings are read and the notice is dismissed). Fingerprinting and media probing still run locally; zero metadata or
  image requests leave the device.
- **Offline mode:** toggling **Offline mode** in Settings immediately sets the shared `OfflineFlag` before the change
  hits `user.db`, stopping in-flight and queued requests. A manual metadata refresh replies with a toast instead of
  clearing the cache or hitting providers.
- **Provider pause:** when a provider returns a transient failure or rate limit error, `ProviderPause` blocks further
  online `match` and `enrich` calls for 5 minutes (monotonic clock), while local NFO/picture details continue to save.
  A manual metadata refresh or returning online resets waiting jobs and lifts the pause.
