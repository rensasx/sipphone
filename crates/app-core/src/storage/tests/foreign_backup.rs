use super::*;

/// A file that somebody has sent as a backup may be anything.
#[test]
fn what_is_no_backup_is_refused_whatever_it_is() {
    let dir = std::env::temp_dir().join(format!("test-no-backup-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("a folder");
    let path = dir.join("backup.toml");
    let nested = format!("a = {}1{}", "[".repeat(100_000), "]".repeat(100_000));
    let bad_line = "version = 1\n[[lines.lines]]\nid = \"../../x\"\n";
    for content in [
        &b"\xff\xfe\x00"[..],
        b"version = ",
        b"{\"json\": 1}",
        nested.as_bytes(),
        bad_line.as_bytes(),
    ] {
        fs::write(&path, content).expect("written");
        assert!(read_bundle(&path).is_err());
    }
    let sparse = fs::File::create(&path).expect("created");
    sparse.set_len(MAX_BUNDLE_BYTES + 1).expect("long");
    assert!(read_bundle(&path).is_err(), "too large");
    assert!(read_bundle(&dir).is_err(), "a folder");
    fs::remove_dir_all(&dir).expect("removed");
}

/// A backup that was saved again on the way, as Windows tools do, is still the same backup.
#[test]
fn a_backup_in_another_unicode_encoding_is_read() {
    let text = "version = 1\n[[contacts]]\nid = 1\nname = \"Ieva Šimkutė\"\nnumber = \"204\"\n";
    let utf16 = |mark: [u8; 2], bytes: fn(u16) -> [u8; 2]| {
        let units = text.encode_utf16().flat_map(bytes);
        mark.into_iter().chain(units).collect::<Vec<u8>>()
    };
    let saved = [
        [b"\xEF\xBB\xBF".as_slice(), text.as_bytes()].concat(),
        utf16([0xFF, 0xFE], u16::to_le_bytes),
        utf16([0xFE, 0xFF], u16::to_be_bytes),
    ];
    for bytes in saved {
        let text = decode_text(&bytes).expect("text");
        assert!(text.starts_with("version") && text.contains("Ieva Šimkutė"));
    }
    assert!(decode_text(&[0xFF, 0xFE, b'v']).is_err(), "half a unit");
    assert!(decode_text(&[0xC3]).is_err(), "no encoding we know");
}
