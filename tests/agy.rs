use rusqlite::Connection;
use std::{fs, process::Command};

#[test]
fn agy_month_deduplicates_responses_and_matches_model_in_jst() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("conversations");
    fs::create_dir(&dir).unwrap();
    let path = dir.join("a.db");
    let c = Connection::open(&path).unwrap();
    c.execute_batch("CREATE TABLE steps(idx INTEGER PRIMARY KEY,metadata BLOB);CREATE TABLE gen_metadata(data BLOB);").unwrap();
    // Dec 1 midnight JST. Usage includes 3 thinking tokens in the 5 output tokens.
    let usage = b"\x08\x01\x10\x0a\x18\x05\x28\x14\x48\x03\x50\x02\x5a\x01r";
    let step = [&b"\x0a\x06\x08\xf0\x9e\xb6\xd8\x06\x4a\x0f"[..], usage].concat();
    c.execute("INSERT INTO steps VALUES(1,?)", [&step]).unwrap();
    let model = b"claude-opus-5-5-medium";
    let rec = [&b"\x22\x0f"[..], usage, &[154, 1, model.len() as u8], model].concat();
    let record = [&[10, rec.len() as u8][..], &rec].concat();
    c.execute("INSERT INTO gen_metadata VALUES(?)", [record])
        .unwrap();
    let mut before = step.clone();
    before[3] -= 1;
    *before.last_mut().unwrap() = b'b';
    c.execute("INSERT INTO steps VALUES(2,?)", [before])
        .unwrap();
    drop(c);
    fs::copy(&path, dir.join("copy.db")).unwrap();
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_aiUsage"))
            .current_dir(tmp.path())
            .env("AGY_HOME", tmp.path())
            .args(["agy", "2026-12", "--month"])
            .output()
            .unwrap()
    };
    let res = run();
    assert!(
        res.status.success(),
        "{}",
        String::from_utf8_lossy(&res.stderr)
    );
    let csv = fs::read_to_string(tmp.path().join("usage.csv")).unwrap();
    assert_eq!(csv.lines().count(), 2);
    assert_eq!(
        csv.lines().nth(1).unwrap(),
        "agy,month,2026-12,2026-12-01T00:00:00+09:00,2027-01-01T00:00:00+09:00,claude-opus-5-5-medium,10,20,0,5,0.000144,35,ログ実測"
    );
}
