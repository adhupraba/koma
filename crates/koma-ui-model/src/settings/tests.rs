use super::*;

#[test]
fn a_failed_switch_goes_back() {
    let mut page = SettingsPage::new();
    assert!(!page.view().offline);
    page.data(SettingsData {
        offline: false,
        notice_seen: true,
    });
    assert!(!page.view().offline);
    assert_eq!(page.toggle_offline(true), SettingsIntent::OfflineMode(true));
    assert!(page.view().offline);
    // Saving failed, so `koma-store` re-sends the old stored state (`offline: false`).
    page.data(SettingsData {
        offline: false,
        notice_seen: true,
    });
    assert!(!page.view().offline);
}
