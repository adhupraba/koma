# Privacy statement and data flows

Koma has no telemetry: it never sends usage data, crash reports or identifiers anywhere
([ADR-0018](adr/0018-no-telemetry.md)). Everything else it stores stays on the computer. This page lists every
request that leaves the device, so users can decide. The app shows the same information in Settings → About
(added to the UI spec before it is built).

## What leaves the device

| Service | What is sent | When | How to stop it |
|---|---|---|---|
| TMDB (API and image CDN) | search titles and years from file names and NFO files, TMDB ids (also those in NFO files), IMDb and TheTVDB ids from NFO files, language; image paths | matching, enriching and showing artwork | offline mode, or remove the TMDB key |
| Fanart.tv | the TMDB id of a film or the TheTVDB id of a show (from TMDB), only when TMDB lacks a poster, a backdrop or a logo in the language of the texts; the project key and the user's personal key if set; picture paths | enriching artwork | offline mode |
| MDBList | TMDB/IMDb ids and the user's account token | showing ratings, only after the user connects an account | disconnect the account, or offline mode |
| OpenSubtitles | a hash computed from the file's size and its first and last 64 KiB **[Verify]** against OpenSubtitles' documentation, the title, languages, the user's token if signed in | only when the user searches for subtitles ("Get more…") | do not use the search, or offline mode |
| GitHub Releases | the Koma version and OS in the `User-Agent` | "Check for updates", about once a day when on **[Call]** | turn the setting off, or offline mode |
| The user's own sources and servers (shares, media servers, cloud accounts) | credentials and file requests | browsing and playing them | remove the source |

Every request reveals the computer's IP address to the service, like any internet request. Requests carry a
descriptive `User-Agent` with the Koma version and no user identifier. Phase 3 services (for example intro
markers) are added here before they ship.

The address that Koma asks for a picture is always one of `image.tmdb.org` or `assets.fanart.tv`. Only that first
address is checked: a redirect from there is followed, to any `https` address.

## Offline mode
A setting that stops every request to third-party services in the table above; local files and the user's own
sources keep working ([ADR-0029](adr/0029-network-tls-and-credentials.md)). At the first start a
notice says that titles are looked up online, names TMDB and Fanart.tv and points to this setting (owner, 2026-12-24;
[UI spec §3](design/ui-spec.md#3-sheets)). It is built in phase 1 step 9.

## What is stored on the computer
- `user.db`: watch history, ratings, favourites, playlists, collections, Home rows, settings, source definitions, which film or show
  you chose for a file or a show name, and for which of them you chose to keep the details of the name instead. Koma
  keeps what you watched and marked, also for files and sources that are gone, until you remove it. Until Koma has a
  command for that, deleting its data folder removes it
  ([ADR-0073](adr/0073-keep-user-history-until-removed.md)). Up to three
  older copies are in `backups/` (made before an update changes the file) and up to three damaged ones beside it (`user-<n>.corrupt`).
- `library.db` and caches: scan results, metadata, artwork and thumbnails (rebuildable).
- Details and pictures from TMDB and Fanart.tv are kept for at most 180 days
  ([ADR-0071](adr/0071-details-and-pictures-kept-for-180-days.md)). The pictures lie in the folder `artwork` of the
  cache folder, at most 2 GiB; a copy of your own picture files is kept there too, without a time limit. The TMDB
  numbers in the keys of `library.db` and `user.db` stay. The 180 days hold only while Koma runs and sweeps the
  cache: what has grown old on a computer where Koma is not started stays there. The app itself does not fetch, store
  or sweep any of this yet (step 11).
- Logs and crash reports, with file names, titles, addresses and secrets redacted
  ([ADR-0028](adr/0028-diagnostics-without-telemetry.md)).
- Passwords and tokens in the OS credential store, never in the database ([ADR-0029](adr/0029-network-tls-and-credentials.md)).

Uninstalling leaves these in place (OS convention). Deleting Koma's data, cache and log folders and its entries
in the credential store (service `io.github.adhupraba.koma`) removes everything. On Linux and macOS the data, log
and crash folders that Koma makes are readable by their user alone (mode 0700). The folders, with
`<id>` = `io.github.adhupraba.koma`:

| | Linux | Windows | macOS |
|---|---|---|---|
| Data (the databases) | `$XDG_DATA_HOME/<id>`, else `~/.local/share/<id>` | `%LOCALAPPDATA%\<id>\data` | `~/Library/Application Support/<id>` |
| Cache | `$XDG_CACHE_HOME/<id>`, else `~/.cache/<id>` | `%LOCALAPPDATA%\<id>\cache` | `~/Library/Caches/<id>` |
| Logs | `$XDG_STATE_HOME/<id>/logs`, else `~/.local/state/<id>/logs` | `%LOCALAPPDATA%\<id>\logs` | `~/Library/Logs/<id>` |
| Crash reports | `crashes` beside `logs` | `%LOCALAPPDATA%\<id>\crashes` | `~/Library/Logs/<id>/crashes` |
