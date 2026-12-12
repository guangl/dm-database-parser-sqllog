use super::parse_record;

#[test]
fn meta_parsing_basic() {
    let raw = b"2025-11-17 16:09:41.123 (EP[2] sess:0xABC thrd:777 user:SYSDBA trxid:0 stmt:0x2 appname:cli) SELECT";
    let rec = parse_record(raw).unwrap();
    assert_eq!(rec.ep, 2);
    assert_eq!(rec.sess_id, "0xABC");
    assert_eq!(rec.thrd_id, "777");
    assert_eq!(rec.username, "SYSDBA");
    assert_eq!(rec.trxid, "0");
    assert_eq!(rec.statement, "0x2");
    assert_eq!(rec.appname, "cli");
}

#[test]
fn meta_parsing_empty_appname() {
    let raw = b"2025-11-17 16:09:41.123 (EP[0] sess:1 thrd:2 user:u trxid:3 stmt:4 appname:) X";
    let rec = parse_record(raw).unwrap();
    assert_eq!(rec.appname, "");
}

#[test]
fn appname_empty_followed_by_ip_colon_single_should_keep_appname_empty() {
    let raw = b"2025-11-17 16:09:41.123 (EP[0] sess:1 thrd:2 user:u trxid:3 stmt:4 appname: ip:10.1.1.1) X";
    let rec = parse_record(raw).unwrap();
    assert_eq!(rec.appname, "");
    assert_eq!(rec.client_ip, "10.1.1.1");
}

#[test]
fn appname_empty_followed_by_ip_triple_colon_should_keep_appname_empty() {
    let raw = b"2025-11-17 16:09:41.123 (EP[0] sess:1 thrd:2 user:u trxid:3 stmt:4 appname: ip:::ffff:10.3.100.68) X";
    let rec = parse_record(raw).unwrap();
    assert_eq!(rec.appname, "");
    assert_eq!(rec.client_ip, "::ffff:10.3.100.68");
}

#[test]
fn meta_parsing_gb18030_username() {
    use ::encoding::all::GB18030;
    use ::encoding::{EncoderTrap, Encoding};

    let username = "用户";
    let user_bytes = GB18030
        .encode(username, EncoderTrap::Strict)
        .expect("encode");

    let mut raw: Vec<u8> = b"2025-11-17 16:09:41.123 (EP[2] sess:0xABC thrd:777 user:".to_vec();
    raw.extend_from_slice(&user_bytes);
    raw.extend_from_slice(b" trxid:0 stmt:0x2 appname:cli) SELECT");

    let rec = parse_record(&raw).unwrap();
    assert_eq!(rec.username, username);
}

#[test]
fn appname_empty_then_take_next_token_as_appname_not_ip() {
    let raw = b"2025-11-17 16:09:41.123 (EP[0] sess:1 thrd:2 user:u trxid:3 stmt:4 appname: [SEL] ip:::ffff:10.0.0.1) X";
    let rec = parse_record(raw).unwrap();
    assert_eq!(rec.appname, "[SEL]");
    assert_eq!(rec.client_ip, "::ffff:10.0.0.1");
}

#[test]
fn regression_empty_appname_preserves_next_field() {
    let raw = b"2025-08-12 10:57:09.548 (EP[0] appname: user:alice ip:127.0.0.1) SELECT 3";
    let rec = parse_record(raw).unwrap();
    assert_eq!(rec.username, "alice");
    assert_eq!(rec.appname, "");
    assert_eq!(rec.client_ip, "127.0.0.1");
}
