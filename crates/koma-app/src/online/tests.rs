use super::*;

#[test]
fn it_starts_offline_with_the_notice_open() {
    for online in [Online::new(), Online::default()] {
        assert!(!online.may_ask());
        assert!(!online.notice_seen());
        // Closing the notice alone does not put Koma online, and neither do the settings alone.
        online.notice_closed();
        assert!(online.notice_seen());
        assert!(!online.may_ask());
        online.stored(false);
        assert!(online.may_ask());
    }
}

#[test]
fn asking_needs_the_notice_closed() {
    let online = Online::new();
    online.stored(false);
    assert!(!online.may_ask());
    online.notice_closed();
    assert!(online.may_ask());
}

#[test]
fn going_offline_holds_until_the_settings_say_otherwise() {
    let online = Online::new();
    online.notice_closed();
    online.stored(false);
    online.go_offline();
    assert!(!online.may_ask());
    online.stored(true);
    assert!(!online.may_ask());
    online.stored(false);
    assert!(online.may_ask());
}

#[test]
fn the_flag_follows_the_switch() {
    let online = Online::new();
    let flag = online.flag();
    assert!(flag.is_offline());
    online.stored(false);
    assert!(!flag.is_offline());
    online.go_offline();
    assert!(flag.is_offline());
}
