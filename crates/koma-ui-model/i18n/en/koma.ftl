# Koma's English texts (docs/i18n.md). Each message without variables has a property of the same name in
# ui/strings.slint; the others are formatted in Rust.

## Top bar

wordmark = KOMA
tab-home = Home
tab-films = Films
tab-shows = Shows
tab-files = Files
back = Back
search = Search
main-menu = Menu

## The menu of the top bar

menu-settings = Settings
# The key for Settings, on macOS with the sign of the Command key.
menu-settings-hint = Ctrl+,
menu-settings-hint-mac = ⌘,
menu-manage-library = Manage library
menu-edit-home = Edit Home
menu-add-files = Add files…
menu-keyboard-shortcuts = Keyboard shortcuts
menu-about = About Koma

## Window buttons

window-minimise = Minimise
window-maximise = Maximise
window-restore = Restore
window-close = Close

## The buttons at the ends of a shelf

shelf-left = Scroll left
shelf-right = Scroll right

## Sheets and toasts

sheet-close = Close
toast-undo = Undo

## Window and database recovery

app-title = Koma
restore-damaged-title = Your Koma data is damaged
restore-missing-title = Your Koma data is missing
restore-damaged-body = Koma could not read your watch history, sources and settings. You can restore the newest backup, start with empty data, or quit without changing anything.
restore-damaged-no-backup-body = Koma could not read your watch history, sources and settings, and no usable backup was found. You can start with empty data, or quit without changing anything.
restore-missing-body = Your watch history, sources and settings are missing, and a backup is available. You can restore the newest backup, start with empty data, or quit without changing anything.
restore-missing-no-backup-body = Your watch history, sources and settings are missing, and no usable backup was found. You can start with empty data, or quit without changing anything.
restore-action-restore = Restore backup
restore-action-empty = Start empty
restore-action-quit = Quit
restore-done = Restored backup { $number } from { $date }.

## Confirm sheet

confirm-cancel = Cancel
confirm-remove-title = Remove { $name }?
confirm-remove-consequence = Its films and shows leave your library. The files on the drive are not touched, and Koma remembers what you watched. Its favourite folders and your choice of folders are forgotten.
confirm-remove-action = Remove
confirm-refresh-title = Refresh all metadata?
confirm-refresh-consequence = Koma asks again for the details of the films and shows it found online, and gets artwork that is missing or new. What you see now stays until the answers arrive, and your watch history is kept.
confirm-refresh-action = Refresh

## First start notice

notice-title = Titles are looked up online
notice-body = Koma looks up your films and shows at TMDB and gets more artwork from Fanart.tv. It sends titles, years, catalogue ids and your language, never your files. To stop this, turn on Offline mode in Settings, Metadata.
notice-open-settings = Open Settings
notice-ok = OK

## Files and folder pages

files-title = Files
files-add = Add files
files-sources = Sources
files-favourites = Favourite folders
files-empty = Add a folder. Koma finds the films and shows in it and brings their artwork and details here.
files-count =
    { $count ->
        [0] No sources
        [one] { $count } source
       *[other] { $count } sources
    }
source-kind-local = Folder
source-looking = Looking…
source-scanning = Scanning…
source-away = Not connected
source-empty = No files found
source-videos =
    { $count ->
        [0] No videos
        [one] { $count } video
       *[other] { $count } videos
    }
favourite-add = Add to favourites
favourite-remove = Remove from favourites
folder-folders = Folders
folder-titles = Films and shows
folder-videos = Other videos
folder-kind = Folder
video-unclear = No clear title in the name
folder-hourly = Koma checks this folder every hour.
folder-away-title = { $name } isn’t connected
folder-away-body = Connect the drive to this computer, then try again. Its films stay in your library while it’s away.
folder-no-files-body = Koma finds no files in { $name }. If it is on a drive, connect the drive and try again. Its titles stay in your library until you remove the source.
folder-try-again = Try again
folder-remove = Remove source
folder-empty-title = Empty folder
folder-empty-body = Videos you put in this folder appear here after the next scan.
folder-no-answer-title = No answer from the disk
folder-no-answer-body = Koma could not read this folder. Go back and open it again to try once more.
toast-still-away = { $name } is still not connected
toast-still-empty = Koma still finds no files in { $name }
library-title = Library
library-films = Films
library-episodes = Episodes
library-others = Other videos
library-review-body = Koma is not sure which titles these are
library-scan = Scan for changes
library-scanning = Scanning
library-refresh = Refresh metadata
library-updated = Last updated { $time }
library-review-count =
    { $count ->
        [one] { $count } title needs review
       *[other] { $count } titles need review
    }
library-no-connected = No source is connected
toast-scan-nothing-new = Scan finished: nothing new
toast-scan-incomplete = Scan finished: could not read everything
toast-scan-new =
    { $count ->
        [one] Scan finished: { $count } new file
       *[other] Scan finished: { $count } new files
    }
toast-scan-missing =
    { $count ->
        [one] Scan finished: { $count } missing
       *[other] Scan finished: { $count } missing
    }
toast-scan-new-missing =
    { $added ->
        [one] Scan finished: { $added } new file, { $missing } missing
       *[other] Scan finished: { $added } new files, { $missing } missing
    }
toast-scan-away = { $name } does not answer
toast-scan-unreadable = { $name } cannot be read right now
add-files-title = Add files
add-files-heading = Add a source
add-files-body = Koma reads your videos where they are. Nothing is copied.
add-files-local-group = On this computer
add-files-folder = Folder
add-files-unavailable = Koma can’t add folders on this system yet.
add-files-name = Name
add-files-path = Path
add-files-name-required = Enter a name for this source.
add-files-cancel = Cancel
add-files-add = Add
toast-source-added = { $name } added. Looking for videos.
settings-title = Settings
settings-metadata = Metadata
settings-offline = Offline mode
settings-offline-body = Stops every request to online services. Your own folders and servers keep working.

## App toasts and folder picker

toast-source-removed = Removed { $name }
toast-refreshing =
    { $count ->
        [0] No titles to refresh
        [one] Refreshing metadata for { $count } title…
       *[other] Refreshing metadata for { $count } titles…
    }
toast-not-watched = Koma can’t watch { $name } for changes and checks it every hour.
toast-folder-inside-source = That folder is already inside { $name }.
toast-folder-contains-source = That folder already contains { $name }.
toast-cannot-refresh = Can’t refresh metadata right now.
toast-library-not-saved = Koma couldn’t save changes to the library.
toast-cannot-save = Koma couldn’t save that change.
toast-damaged = Koma’s library database looks damaged and will be checked at the next start.
toast-not-watched-unnamed = Koma can’t watch this folder for changes and checks it every hour.
toast-cannot-pick-folder = Koma couldn’t open the folder dialog.
toast-folder-not-unicode = That folder’s path isn’t valid Unicode.
toast-folder-whole-system = Koma can’t add the whole system as a source.
toast-folder-inside-other = That folder is already inside another source.
toast-folder-contains-other = That folder already contains another source.
toast-folder-not-readable = Koma can’t read that folder.
pick-folder-title = Choose a folder

## Films and Shows pages

sort-added = Recently added
sort-title = Title
sort-year = Year
sort-rating = Rating
sort-length = Length
sort-show = Show
sort-genre = Genre
filter-all = All
filter-unwatched = Unwatched
filter-in-progress = In progress
filter-any-genre = Any genre
view-grid = Grid view
view-list = List view
titles-looking = Looking…
titles-no-matches = No matches
titles-empty-films = No films yet
titles-empty-shows = No shows yet
titles-no-match-films = No films match these filters.
titles-no-match-shows = No shows match these filters.
titles-clear-filters = Clear filters
sort-description = Sort and filter
state-unwatched = Unwatched
state-watched = Watched
state-in-progress = In progress
count-unwatched = unwatched
count-in-progress = in progress
titles-count-films =
    { $count ->
        [one] { $count } film
       *[other] { $count } films
    }
titles-count-shows =
    { $count ->
        [one] { $count } show
       *[other] { $count } shows
    }
titles-count-films-filtered =
    { $count ->
        [one] { $count } film, { $filters }
       *[other] { $count } films, { $filters }
    }
titles-count-shows-filtered =
    { $count ->
        [one] { $count } show, { $filters }
       *[other] { $count } shows, { $filters }
    }
titles-filters-join = { $first }, { $second }
title-seasons =
    { $count ->
        [one] { $count } season
       *[other] { $count } seasons
    }
title-episodes =
    { $count ->
        [one] { $count } episode
       *[other] { $count } episodes
    }
duration-hours-minutes = { $hours }h { $minutes }m
title-rating = { $rating }%

## Player
player-play = Play
player-pause = Pause
player-loading = Loading
player-episode = Season { $season }, episode { $episode }: { $title }
player-episode-number = Episode { $episode }: { $title }
toast-cannot-play = This video cannot be played
