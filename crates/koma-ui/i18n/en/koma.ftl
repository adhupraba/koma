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
