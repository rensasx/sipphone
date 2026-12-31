use super::*;

/// A file that somebody has sent as a backup may be anything.
#[test]
fn what_is_no_backup_is_refused_whatever_it_is() {
    let dir = std::env::temp_dir().join(format!("sipphone-no-backup-{}", std::process::id()));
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
