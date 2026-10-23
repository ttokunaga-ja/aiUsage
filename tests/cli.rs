use serde_json::json;
use std::{
    fs,
    io::Write,
    process::{Command, Stdio},
    sync::Mutex,
};
use tempfile::TempDir;

// A concurrent Linux fork can inherit a copied executable's write descriptor
// before CLOEXEC closes it, causing ETXTBSY. Serialize these copy/spawn tests.
static PROCESS_TESTS: Mutex<()> = Mutex::new(());

fn fixture() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("projects")).unwrap();
    let mut rows = Vec::new();
    for (n, stamp) in [
        "2025-12-31T14:59:59Z",
        "2026-08-31T14:59:59Z",
        "2026-08-31T15:00:00Z",
        "2026-09-30T14:59:59Z",
        "2026-09-30T15:00:00Z",
    ]
    .iter()
    .enumerate()
    {
        rows.push(json!({"type":"assistant", "timestamp":stamp, "requestId":format!("r{n}"), "message":{"id":format!("m{n}"),"model":"claude-opus-5-5", "usage":{"input_tokens":10,"cache_read_input_tokens":20,"cache_creation_input_tokens":30,"cache_creation":{"ephemeral_1h_input_tokens":30},"output_tokens":40}}}).to_string());
    }
    fs::write(dir.path().join("projects/events.jsonl"), rows.join("\n")).unwrap();
    dir
}
fn invoke(config: &TempDir, output: &TempDir, flags: &[&str], reply: &str) -> std::process::Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_aiUsage"))
        .arg("claude")
        .args(flags)
        .env("CLAUDE_CONFIG_DIR", config.path())
        .current_dir(output.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(reply.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}
fn input(path: &std::path::Path) -> u64 {
    let mut reader = csv::Reader::from_path(path.join("usage.csv")).unwrap();
    assert_eq!(reader.headers().unwrap().len(), 13);
    let records: Vec<_> = reader.records().map(Result::unwrap).collect();
    assert_eq!(records.len(), 1);
    records[0][6].parse().unwrap()
}

#[test]
fn ungrouped_ranges_produce_thirteen_columns_and_one_row_per_model() {
    let _process_guard = PROCESS_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let config = fixture();
    for (flags, expected) in [
        (vec!["2026-09"], 20),
        (vec!["2026-09-30"], 10),
        (vec!["2026"], 40),
        (vec!["--from", "2026-09-01"], 30),
        (vec!["--to", "2026-09-30"], 40),
        (vec!["--from", "2026-09-01", "--to", "2026-09-30"], 20),
        (vec![], 50),
    ] {
        let output = tempfile::tempdir().unwrap();
        let result = invoke(&config, &output, &flags, "");
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(input(output.path()), expected);
        assert_eq!(fs::read_dir(output.path()).unwrap().count(), 1);
    }
}

#[test]
fn monthly_and_daily_grouping_split_multiple_periods_in_one_run() {
    let _guard = PROCESS_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let config = fixture();
    for (flags, expected) in [
        (
            vec!["--month", "2026"],
            vec![("2026-08", "10"), ("2026-09", "20"), ("2026-10", "10")],
        ),
        (
            vec!["--day", "2026-09"],
            vec![("2026-09-01", "10"), ("2026-09-30", "10")],
        ),
    ] {
        let output = tempfile::tempdir().unwrap();
        let result = invoke(&config, &output, &flags, "");
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let mut reader = csv::Reader::from_path(output.path().join("usage.csv")).unwrap();
        assert_eq!(
            reader.headers().unwrap().iter().collect::<Vec<_>>(),
            [
                "サービス",
                "集計単位",
                "期間",
                "集計開始",
                "集計終了",
                "区分",
                "通常入力",
                "キャッシュ読込",
                "キャッシュ書込",
                "出力",
                "API参考換算USD",
                "総トークン",
                "算定方法"
            ]
        );
        let rows: Vec<_> = reader.records().map(Result::unwrap).collect();
        assert_eq!(rows.len(), expected.len());
        for (row, (label, count)) in rows.iter().zip(expected) {
            assert_eq!(&row[0], "claude");
            assert_eq!(&row[2], label);
            assert_eq!(&row[6], count);
        }
    }
}

#[test]
fn grouping_clips_bounds_skips_empty_buckets_and_handles_precision_open_ends() {
    let _guard = PROCESS_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let config = fixture();
    for (flags, expected) in [
        (
            vec!["--month", "--from", "2026-09-15", "--to", "2026-09"],
            vec![(
                "month",
                "2026-09",
                "2026-09-15T00:00:00+09:00",
                "2026-10-01T00:00:00+09:00",
                "10",
            )],
        ),
        (
            vec!["--year", "--to", "2026-09"],
            vec![
                (
                    "year",
                    "2025",
                    "2025-12-31T23:59:59+09:00",
                    "2026-01-01T00:00:00+09:00",
                    "10",
                ),
                (
                    "year",
                    "2026",
                    "2026-01-01T00:00:00+09:00",
                    "2026-10-01T00:00:00+09:00",
                    "30",
                ),
            ],
        ),
        (
            vec!["--from", "2026-09", "--to", "2026-09"],
            vec![(
                "total",
                "total",
                "2026-09-01T00:00:00+09:00",
                "2026-10-01T00:00:00+09:00",
                "20",
            )],
        ),
        (vec!["2026-07", "--day"], vec![]),
    ] {
        let output = tempfile::tempdir().unwrap();
        let result = invoke(&config, &output, &flags, "");
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let mut reader = csv::Reader::from_path(output.path().join("usage.csv")).unwrap();
        let rows: Vec<_> = reader.records().map(Result::unwrap).collect();
        assert_eq!(rows.len(), expected.len());
        for (row, (unit, label, start, end, count)) in rows.iter().zip(expected) {
            assert_eq!(&row[1], unit);
            assert_eq!(&row[2], label);
            assert_eq!(&row[3], start);
            assert_eq!(&row[4], end);
            assert_eq!(&row[6], count);
        }
    }
}

#[test]
fn all_logs_are_monthly_grouped_without_total_or_missing_month_rows() {
    let _guard = PROCESS_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let config = fixture();
    let output = tempfile::tempdir().unwrap();
    let result = invoke(&config, &output, &["--month"], "");
    assert!(result.status.success());
    let mut reader = csv::Reader::from_path(output.path().join("usage.csv")).unwrap();
    let rows: Vec<_> = reader.records().map(Result::unwrap).collect();
    assert_eq!(
        rows.iter().map(|r| (&r[2], &r[6])).collect::<Vec<_>>(),
        [
            ("2025-12", "10"),
            ("2026-08", "10"),
            ("2026-09", "20"),
            ("2026-10", "10")
        ]
    );
    assert_eq!(&rows[0][3], "2025-12-31T23:59:59+09:00");
}

#[test]
fn model_rows_are_sorted_within_each_bucket_and_unknown_prices_stay_blank() {
    let _guard = PROCESS_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let config = fixture();
    let make = |n, stamp, model| {
        json!({"type":"assistant", "timestamp":stamp, "requestId":format!("extra-r{n}"), "message":{"id":format!("extra-m{n}"),"model":model, "usage":{"input_tokens":1,"cache_read_input_tokens":0,"cache_creation_input_tokens":0,"output_tokens":2}}}).to_string()
    };
    fs::write(
        config.path().join("projects/extra.jsonl"),
        [
            make(1, "2026-09-10T00:00:00Z", "z-unknown,quoted"),
            make(2, "2026-09-10T00:00:00Z", "a-unknown"),
            make(3, "2026-10-01T00:00:00Z", "a-unknown"),
        ]
        .join("\n"),
    )
    .unwrap();
    let output = tempfile::tempdir().unwrap();
    assert!(
        invoke(&config, &output, &["--month", "--from", "2026-09"], "")
            .status
            .success()
    );
    let mut reader = csv::Reader::from_path(output.path().join("usage.csv")).unwrap();
    let rows: Vec<_> = reader.records().map(Result::unwrap).collect();
    assert_eq!(
        rows.iter().map(|r| (&r[2], &r[5])).collect::<Vec<_>>(),
        [
            ("2026-09", "a-unknown"),
            ("2026-09", "claude-opus-5-5"),
            ("2026-09", "z-unknown,quoted"),
            ("2026-10", "a-unknown"),
            ("2026-10", "claude-opus-5-5")
        ]
    );
    assert_eq!(&rows[0][10], "");
    assert_eq!(&rows[2][10], "");
    assert!(!rows[1][10].is_empty());
}

#[test]
fn every_token_and_usd_total_is_conserved_across_grouping_units() {
    let _guard = PROCESS_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let config = fixture();
    let mut totals = Vec::new();
    for flags in [
        vec!["2026"],
        vec!["2026", "--day"],
        vec!["2026", "--month"],
        vec!["2026", "--year"],
    ] {
        let output = tempfile::tempdir().unwrap();
        assert!(invoke(&config, &output, &flags, "").status.success());
        let mut reader = csv::Reader::from_path(output.path().join("usage.csv")).unwrap();
        let mut sum = [0_u128; 5];
        for row in reader.records().map(Result::unwrap) {
            for (index, total) in sum[..4].iter_mut().enumerate() {
                *total += row[index + 6].parse::<u128>().unwrap();
            }
            let (whole, fraction) = row[10].split_once('.').unwrap();
            assert!(fraction.len() <= 15);
            sum[4] += whole.parse::<u128>().unwrap() * 1_000_000_000_000_000
                + fraction.parse::<u128>().unwrap() * 10_u128.pow(15 - fraction.len() as u32);
        }
        totals.push(sum);
    }
    assert_eq!(&totals[0][..4], [40, 80, 120, 160]);
    assert!(totals[0][4] > 0);
    assert!(totals.iter().all(|sum| *sum == totals[0]));
}

#[test]
fn missing_price_for_one_event_blanks_only_its_bucket_model() {
    let _guard = PROCESS_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let config = fixture();
    let ambiguous = json!({"type":"assistant", "timestamp":"2026-09-10T00:00:00Z", "requestId":"ambiguous-r", "message":{"id":"ambiguous-m", "model":"claude-opus-5-5", "usage":{"input_tokens":1, "cache_read_input_tokens":0, "cache_creation_input_tokens":5, "output_tokens":2}}});
    fs::write(
        config.path().join("projects/ambiguous.jsonl"),
        ambiguous.to_string(),
    )
    .unwrap();
    let output = tempfile::tempdir().unwrap();
    assert!(
        invoke(&config, &output, &["--month", "--from", "2026-09"], "")
            .status
            .success()
    );
    let mut reader = csv::Reader::from_path(output.path().join("usage.csv")).unwrap();
    let rows: Vec<_> = reader.records().map(Result::unwrap).collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(&rows[0][2], "2026-09");
    assert_eq!(&rows[0][6], "21");
    assert_eq!(&rows[0][8], "65");
    assert_eq!(&rows[0][10], "");
    assert_eq!(&rows[1][2], "2026-10");
    assert!(!rows[1][10].is_empty());
}

#[test]
fn overwrite_requires_affirmative_input_and_eof_preserves_original() {
    let _process_guard = PROCESS_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let config = fixture();
    let output = tempfile::tempdir().unwrap();
    let path = output.path().join("usage.csv");
    fs::write(&path, "original").unwrap();
    for reply in ["", "n\n", "anything\n"] {
        let result = invoke(&config, &output, &[], reply);
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("上書き"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "original");
    }
    let result = invoke(&config, &output, &["2026-09"], "y\n");
    assert!(result.status.success());
    assert_eq!(input(output.path()), 20);
}

#[test]
fn invalid_periods_and_removed_options_do_not_create_output() {
    let _process_guard = PROCESS_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let config = fixture();
    for flags in [
        vec!["--all"],
        vec!["--day", "--month"],
        vec!["2026-09", "--from", "2026"],
        vec!["2026-09", "--to", "2026"],
        vec!["2026-02-30"],
        vec!["--output", "other.csv"],
        vec!["--group-by", "model"],
        vec!["--from", "2026-09-30", "--to", "2026-09-01"],
    ] {
        let output = tempfile::tempdir().unwrap();
        assert!(!invoke(&config, &output, &flags, "").status.success());
        assert_eq!(fs::read_dir(output.path()).unwrap().count(), 0);
    }
}

#[test]
fn chatgpt_alias_reads_codex_cache_and_anchors_before_period() {
    let _process_guard = PROCESS_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let config = tempfile::tempdir().unwrap();
    fs::create_dir(config.path().join("sessions")).unwrap();
    let u = |input, cached, output| json!({"input_tokens":input,"cached_input_tokens":cached,"output_tokens":output,"reasoning_output_tokens":0,"total_tokens":input+output});
    let first = u(100, 80, 10);
    let rows = [
        json!({"type":"session_meta","payload":{"id":"id","model_provider":"openai"}}),
        json!({"type":"turn_context","payload":{"model":"gpt-6.1-sol"}}),
        json!({"type":"event_msg","timestamp":"2026-08-31T23:59:59Z","payload":{"type":"token_count","info":{"total_token_usage":first,"last_token_usage":first}}}),
        json!({"type":"event_msg","timestamp":"2026-09-01T00:00:00Z","payload":{"type":"token_count","info":{"total_token_usage":u(200,160,20),"last_token_usage":u(100,80,10)}}}),
    ];
    fs::write(
        config
            .path()
            .join("sessions/rollout-11111111-1111-1111-1111-111111111111.jsonl"),
        rows.iter().map(|r| format!("{r}\n")).collect::<String>(),
    )
    .unwrap();
    let output = tempfile::tempdir().unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_aiUsage"))
        .args(["chatgpt", "--month", "2026-09"])
        .env("CODEX_HOME", config.path())
        .env("PATH", mock_codex(&config))
        .current_dir(output.path())
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let mut reader = csv::Reader::from_path(output.path().join("usage.csv")).unwrap();
    let row = reader.records().next().unwrap().unwrap();
    assert_eq!(
        row.iter().collect::<Vec<_>>(),
        [
            "chatgpt",
            "month",
            "2026-09",
            "2026-09-01T00:00:00+00:00",
            "2026-10-01T00:00:00+00:00",
            "gpt-6.1-sol",
            "20",
            "80",
            "0",
            "10",
            "0.000148",
            "110",
            "ログ実測"
        ]
    );
}

fn codex_compressed_fixture(compressed: bool) -> TempDir {
    let config = tempfile::tempdir().unwrap();
    fs::create_dir(config.path().join("sessions")).unwrap();
    let usage = json!({"input_tokens":100,"cached_input_tokens":80,"output_tokens":10,"reasoning_output_tokens":0,"total_tokens":110});
    let rows = [
        json!({"type":"session_meta","payload":{"id":"11111111-1111-1111-1111-111111111111","model_provider":"openai"}}),
        json!({"type":"turn_context","payload":{"model":"gpt-6.1-sol"}}),
        json!({"type":"event_msg","timestamp":"2026-09-01T00:00:00Z","payload":{"type":"token_count","info":{"total_token_usage":usage,"last_token_usage":usage}}}),
    ];
    let bytes = rows.iter().map(|r| format!("{r}\n")).collect::<String>();
    let path = config
        .path()
        .join("sessions/rollout-11111111-1111-1111-1111-111111111111.jsonl");
    if compressed {
        fs::write(
            path.with_extension("jsonl.zst"),
            zstd::stream::encode_all(bytes.as_bytes(), 1).unwrap(),
        )
        .unwrap();
    } else {
        fs::write(path, bytes).unwrap();
    }
    config
}

fn invoke_codex(config: &TempDir, output: &TempDir, reply: &str) -> std::process::Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_aiUsage"))
        .args(["chatgpt", "2026-09", "--month"])
        .env("CODEX_HOME", config.path())
        .env("PATH", mock_codex(config))
        .current_dir(output.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(reply.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn compressed_codex_only_produces_identical_csv_to_plain_logs() {
    let _guard = PROCESS_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut csvs = Vec::new();
    for compressed in [false, true] {
        let config = codex_compressed_fixture(compressed);
        let output = tempfile::tempdir().unwrap();
        let result = invoke_codex(&config, &output, "");
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        csvs.push(fs::read(output.path().join("usage.csv")).unwrap());
    }
    assert_eq!(csvs[0], csvs[1]);
}

#[test]
fn corrupt_or_truncated_compressed_codex_preserves_existing_csv() {
    let _guard = PROCESS_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    for fault in ["truncated", "trailing", "invalid"] {
        let config = codex_compressed_fixture(true);
        let path = config
            .path()
            .join("sessions/rollout-11111111-1111-1111-1111-111111111111.jsonl.zst");
        let mut bytes = fs::read(&path).unwrap();
        match fault {
            "truncated" => {
                bytes.pop();
            }
            "trailing" => bytes.extend_from_slice(b"trailing corruption"),
            "invalid" => bytes = b"invalid zstd stream".to_vec(),
            _ => unreachable!(),
        }
        fs::write(&path, bytes).unwrap();
        let output = tempfile::tempdir().unwrap();
        fs::write(output.path().join("usage.csv"), b"original csv\n").unwrap();
        let result = invoke_codex(&config, &output, "y\n");
        assert!(!result.status.success(), "unexpected success: {fault}");
        assert!(String::from_utf8_lossy(&result.stderr).contains("jsonl.zst"));
        assert_eq!(
            fs::read(output.path().join("usage.csv")).unwrap(),
            b"original csv\n"
        );
        assert_eq!(fs::read_dir(output.path()).unwrap().count(), 1);
    }
}

#[test]
fn daybreak_csv_is_priced_without_unknown_model_warning() {
    let _guard = PROCESS_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let config = tempfile::tempdir().unwrap();
    fs::create_dir(config.path().join("sessions")).unwrap();
    let usage = json!({"input_tokens":100,"cached_input_tokens":80,"output_tokens":10,"reasoning_output_tokens":0,"total_tokens":110});
    let rows = [
        json!({"type":"session_meta","payload":{"id":"daybreak","model_provider":"openai"}}),
        json!({"type":"turn_context","payload":{"model":"gpt-daybreak-blue-latest"}}),
        json!({"type":"event_msg","timestamp":"2026-10-09T00:00:00Z","payload":{"type":"token_count","info":{"total_token_usage":usage,"last_token_usage":usage}}}),
    ];
    fs::write(
        config
            .path()
            .join("sessions/rollout-22222222-2222-2222-2222-222222222222.jsonl"),
        rows.iter().map(|r| format!("{r}\n")).collect::<String>(),
    )
    .unwrap();
    let output = tempfile::tempdir().unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_aiUsage"))
        .args(["chatgpt", "2026-10", "--month"])
        .env("CODEX_HOME", config.path())
        .env("PATH", mock_codex(&config))
        .current_dir(output.path())
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(!String::from_utf8_lossy(&result.stderr).contains("空欄"));
    let mut reader = csv::Reader::from_path(output.path().join("usage.csv")).unwrap();
    let row = reader.records().next().unwrap().unwrap();
    assert_eq!(&row[5], "gpt-daybreak-blue-latest");
    assert_eq!(&row[10], "0.000312");
}

#[test]
fn haiku_csv_uses_total_prompt_length_and_preserves_both_write_ttls() {
    let _guard = PROCESS_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let config = tempfile::tempdir().unwrap();
    fs::create_dir(config.path().join("projects")).unwrap();
    let rows = [10000,10001].into_iter().enumerate().map(|(n,input)| json!({"type":"assistant","timestamp":"2026-10-09T00:00:00Z","requestId":format!("r{n}"),"message":{"id":format!("m{n}"),"model":"claude-haiku-5-5","usage":{"input_tokens":input,"cache_read_input_tokens":10000,"cache_creation_input_tokens":80000,"cache_creation":{"ephemeral_5m_input_tokens":40000,"ephemeral_1h_input_tokens":40000},"output_tokens":10000}}}).to_string()).collect::<Vec<_>>().join("\n");
    fs::write(config.path().join("projects/haiku.jsonl"), rows).unwrap();
    let output = tempfile::tempdir().unwrap();
    let result = invoke(&config, &output, &["2026-10"], "");
    assert!(result.status.success());
    assert!(!String::from_utf8_lossy(&result.stderr).contains("空欄"));
    let mut reader = csv::Reader::from_path(output.path().join("usage.csv")).unwrap();
    let row = reader.records().next().unwrap().unwrap();
    assert_eq!(&row[10], "0.1146005");
}

#[test]
fn copied_executable_works_in_a_unicode_directory_without_checkout() {
    let _process_guard = PROCESS_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let config = fixture();
    let output = tempfile::Builder::new()
        .prefix("aiUsage Windows 日本語 ")
        .tempdir()
        .unwrap();
    let copied = output.path().join(if cfg!(windows) {
        "aiUsage.exe"
    } else {
        "aiUsage"
    });
    fs::copy(env!("CARGO_BIN_EXE_aiUsage"), &copied).unwrap();
    for version in ["--version", "-V"] {
        let result = Command::new(&copied)
            .arg(version)
            .current_dir(output.path())
            .output()
            .unwrap();
        assert!(result.status.success());
        assert_eq!(
            String::from_utf8(result.stdout).unwrap().trim(),
            concat!("aiUsage ", env!("CARGO_PKG_VERSION"))
        );
    }
    let result = Command::new(&copied)
        .args(["claude"])
        .env("CLAUDE_CONFIG_DIR", config.path())
        .current_dir(output.path())
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(input(output.path()), 50);
}

#[test]
fn update_rejects_usage_options_without_writing_csv() {
    let _process_guard = PROCESS_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let output = tempfile::tempdir().unwrap();
    for flags in [
        vec!["--all"],
        vec!["--month", "2026-09"],
        vec!["--from", "2026-09-01"],
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_aiUsage"))
            .arg("update")
            .args(flags)
            .current_dir(output.path())
            .output()
            .unwrap();
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("unexpected argument"));
        assert_eq!(fs::read_dir(output.path()).unwrap().count(), 0);
    }
}

fn copied_uninstaller(dir: &TempDir) -> std::path::PathBuf {
    let path = dir.path().join(if cfg!(windows) {
        "日本語 ' $ & uninstall.exe"
    } else {
        "日本語 ' $ & uninstall"
    });
    fs::copy(env!("CARGO_BIN_EXE_aiUsage"), &path).unwrap();
    path
}

fn uninstall(path: &std::path::Path, reply: &str) -> std::process::Output {
    let mut child = Command::new(path)
        .arg("uninstall")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(reply.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn uninstall_cancellation_and_no_bypass_preserve_copied_executable_and_neighbors() {
    let _guard = PROCESS_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let executable = copied_uninstaller(&dir);
    let before = fs::read(&executable).unwrap();
    for reply in ["", "\n", "n\n", "anything\n"] {
        let result = uninstall(&executable, reply);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(stderr.contains(&fs::canonicalize(&executable).unwrap().display().to_string()));
        assert!(stderr.contains("[y/N]"));
        assert_eq!(fs::read(&executable).unwrap(), before);
    }
    for flag in ["--yes", "--force", "-y"] {
        assert!(
            !Command::new(&executable)
                .args(["uninstall", flag])
                .output()
                .unwrap()
                .status
                .success()
        );
        assert_eq!(fs::read(&executable).unwrap(), before);
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn uninstall_affirmative_removes_only_copied_executable() {
    let _guard = PROCESS_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    for reply in ["y\n", "yes\n", "はい\n"] {
        let dir = tempfile::tempdir().unwrap();
        let executable = copied_uninstaller(&dir);
        for name in ["usage.csv", "log.jsonl", "config.json", "other-tool"] {
            fs::write(dir.path().join(name), name).unwrap();
        }
        let result = uninstall(&executable, reply);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        #[cfg(windows)]
        wait_for_uninstall_receipt(&result);
        assert!(!executable.exists());
        for name in ["usage.csv", "log.jsonl", "config.json", "other-tool"] {
            assert_eq!(fs::read_to_string(dir.path().join(name)).unwrap(), name);
        }
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 4);
    }
}

#[test]
fn uninstall_refuses_a_replacement_made_during_confirmation() {
    use std::io::Read;
    let _guard = PROCESS_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let executable = copied_uninstaller(&dir);
    let mut child = Command::new(&executable)
        .arg("uninstall")
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let mut preview = Vec::new();
    while !preview.ends_with(b"[y/N]: ") {
        let mut byte = [0];
        assert_eq!(stderr.read(&mut byte).unwrap(), 1);
        preview.push(byte[0]);
    }
    let retained = dir.path().join("retained-running-binary");
    fs::rename(&executable, &retained).unwrap();
    fs::write(&executable, b"replacement must survive").unwrap();
    child.stdin.take().unwrap().write_all(b"yes\n").unwrap();
    let mut remainder = String::new();
    stderr.read_to_string(&mut remainder).unwrap();
    assert!(!child.wait().unwrap().success());
    assert!(remainder.contains("変更"));
    assert_eq!(fs::read(&executable).unwrap(), b"replacement must survive");
    assert!(retained.exists());
}

#[cfg(windows)]
fn wait_for_uninstall_receipt(result: &std::process::Output) {
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(stderr.contains("削除を予約"));
    let receipt = stderr
        .lines()
        .find_map(|line| {
            line.strip_prefix("結果の記録: ")
                .and_then(|line| line.split_once("（status:").map(|(path, _)| path))
        })
        .unwrap()
        .trim();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(45);
    loop {
        let record: serde_json::Value =
            serde_json::from_slice(&fs::read(receipt).unwrap()).unwrap();
        if record["status"] == "deleted" {
            break;
        }
        assert_ne!(record["status"], "failed", "{record}");
        assert!(std::time::Instant::now() < deadline, "{record}");
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    fs::remove_dir_all(std::path::Path::new(receipt).parent().unwrap()).unwrap();
}

#[cfg(windows)]
#[test]
fn uninstall_ignores_inherited_incompatible_powershell_modules() {
    let _guard = PROCESS_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let executable = copied_uninstaller(&dir);
    let modules = dir.path().join("shadow-modules");
    let utility = modules.join("Microsoft.PowerShell.Utility");
    fs::create_dir_all(&utility).unwrap();
    fs::write(utility.join("Microsoft.PowerShell.Utility.psd1"),
        "@{ RootModule='Microsoft.PowerShell.Utility.psm1'; ModuleVersion='7.0.0'; GUID='159b5e0e-66b7-4e52-ab34-c7c9e27c91bd'; FunctionsToExport=@('Get-FileHash','ConvertTo-Json'); PowerShellVersion='5.1' }").unwrap();
    fs::write(utility.join("Microsoft.PowerShell.Utility.psm1"),
        "function Get-FileHash { throw 'Incompatible inherited module selected' }; function ConvertTo-Json { throw 'Incompatible inherited module selected' }; Export-ModuleMember -Function Get-FileHash,ConvertTo-Json").unwrap();
    let mut inherited = modules.into_os_string();
    inherited.push(";");
    inherited.push(
        std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap())
            .join("System32/WindowsPowerShell/v1.0/Modules"),
    );
    let mut child = Command::new(&executable)
        .arg("uninstall")
        .env("PSModulePath", inherited)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"yes\n").unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    wait_for_uninstall_receipt(&result);
    assert!(!executable.exists());
    assert!(utility.join("Microsoft.PowerShell.Utility.psd1").exists());
}

// Compile a native mock once so the same subprocess protocol runs on Windows.
fn mock_codex(config: &TempDir) -> std::ffi::OsString {
    static MOCK: std::sync::OnceLock<TempDir> = std::sync::OnceLock::new();
    let dir = MOCK.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        let result = Command::new("rustc")
            .arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/codex.rs"))
            .arg("-o")
            .arg(
                dir.path()
                    .join(format!("codex{}", std::env::consts::EXE_SUFFIX)),
            )
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        dir
    });
    let response = config.path().join("official-response.json");
    if !response.exists() {
        fs::write(&response, r#"{"id":1,"result":{"dailyUsageBuckets":[]}}"#).unwrap();
    }
    let mut paths = vec![dir.path().to_path_buf()];
    paths.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    std::env::join_paths(paths).unwrap()
}
fn official_response(config: &TempDir, value: serde_json::Value) {
    fs::write(
        config.path().join("official-response.json"),
        value.to_string(),
    )
    .unwrap();
}
fn write_codex_event(config: &TempDir, id: u64, stamp: &str, model: &str, counts: [u64; 4]) {
    fs::create_dir_all(config.path().join("sessions")).unwrap();
    let [input, read, write, output] = counts;
    let usage = json!({"input_tokens":input+read+write,"cached_input_tokens":read,"cache_write_input_tokens":write,"output_tokens":output,"reasoning_output_tokens":0,"total_tokens":input+read+write+output});
    let id = format!("00000000-0000-0000-0000-{id:012}");
    let rows = [
        json!({"type":"session_meta","payload":{"id":id,"model_provider":"openai"}}),
        json!({"type":"turn_context","payload":{"model":model}}),
        json!({"type":"event_msg","timestamp":stamp,"payload":{"type":"token_count","info":{"total_token_usage":usage,"last_token_usage":usage}}}),
    ];
    fs::write(
        config.path().join(format!("sessions/rollout-{id}.jsonl")),
        rows.iter().map(|r| format!("{r}\n")).collect::<String>(),
    )
    .unwrap();
}
#[test]
fn official_daily_totals_scale_models_unknown_days_and_missing_api_days() {
    let _guard = PROCESS_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let config = tempfile::tempdir().unwrap();
    write_codex_event(
        &config,
        1,
        "2026-09-01T00:00:00Z",
        "gpt-6.1-sol",
        [10, 80, 0, 10],
    );
    write_codex_event(
        &config,
        2,
        "2026-09-01T23:59:59Z",
        "gpt-6-luna",
        [20, 70, 0, 10],
    );
    write_codex_event(
        &config,
        3,
        "2026-09-03T00:00:00Z",
        "gpt-6.1-sol",
        [10, 30, 0, 10],
    );
    write_codex_event(
        &config,
        4,
        "2026-08-31T23:59:59Z",
        "gpt-6.1-sol",
        [10, 30, 0, 10],
    );
    official_response(
        &config,
        json!({"id":1,"result":{"dailyUsageBuckets":[{"startDate":"2026-09-01","tokens":330},{"startDate":"2026-09-02","tokens":100}]}}),
    );
    let output = tempfile::tempdir().unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_aiUsage"))
        .args(["chatgpt", "2026-09", "--day"])
        .env("CODEX_HOME", config.path())
        .env("PATH", mock_codex(&config))
        .current_dir(output.path())
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let mut reader = csv::Reader::from_path(output.path().join("usage.csv")).unwrap();
    assert_eq!(reader.headers().unwrap().len(), 13);
    let rows = reader.records().map(Result::unwrap).collect::<Vec<_>>();
    assert_eq!(rows.len(), 4);
    assert_eq!(
        rows.iter()
            .map(|r| r[11].parse::<u64>().unwrap())
            .sum::<u64>(),
        480
    );
    let scaled = rows
        .iter()
        .filter(|r| r[2] == *"2026-09-01")
        .collect::<Vec<_>>();
    assert_eq!(scaled.len(), 2);
    for row in scaled {
        assert_eq!(&row[12], "公式総量による比例推計");
        assert_eq!(&row[3], "2026-09-01T00:00:00+00:00");
        assert_eq!(
            (6..10).map(|i| row[i].parse::<u64>().unwrap()).sum::<u64>(),
            row[11].parse::<u64>().unwrap()
        );
    }
    let unknown = rows.iter().find(|r| r[5] == *"内訳不明").unwrap();
    assert!((6..11).all(|i| unknown[i].is_empty()));
    assert_eq!(&unknown[11], "100");
    assert_eq!(&unknown[12], "内訳不明");
    let raw = rows.iter().find(|r| r[2] == *"2026-09-03").unwrap();
    assert_eq!(&raw[12], "ログ実測");
    assert_eq!(&raw[11], "50");
    assert!(String::from_utf8_lossy(&result.stderr).contains("ログ実測"));
}
#[test]
fn official_only_works_without_log_directories_and_api_failure_preserves_csv() {
    let _guard = PROCESS_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let config = tempfile::tempdir().unwrap();
    let output = tempfile::tempdir().unwrap();
    official_response(
        &config,
        json!({"id":1,"result":{"dailyUsageBuckets":[{"startDate":"2026-09-01","tokens":123}]}}),
    );
    let result = invoke_codex(&config, &output, "");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let before = fs::read(output.path().join("usage.csv")).unwrap();
    for value in [
        json!({"id":1,"error":{"code":-1,"message":"unavailable"}}),
        json!({"id":1,"result":{"dailyUsageBuckets":null}}),
    ] {
        official_response(&config, value);
        let result = invoke_codex(&config, &output, "y\n");
        assert!(!result.status.success());
        assert_eq!(fs::read(output.path().join("usage.csv")).unwrap(), before);
    }
}

#[test]
fn official_calibration_is_conserved_across_grouping_units() {
    let _guard = PROCESS_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let config = tempfile::tempdir().unwrap();
    write_codex_event(
        &config,
        1,
        "2026-09-01T00:00:00Z",
        "gpt-6.1-sol",
        [1, 3, 0, 1],
    );
    write_codex_event(
        &config,
        2,
        "2026-09-02T00:00:00Z",
        "gpt-6.1-sol",
        [2, 6, 0, 2],
    );
    write_codex_event(
        &config,
        3,
        "2026-09-03T00:00:00Z",
        "gpt-6.1-sol",
        [1, 3, 0, 1],
    );
    official_response(
        &config,
        json!({"id":1,"result":{"dailyUsageBuckets":[{"startDate":"2026-09-01","tokens":13},{"startDate":"2026-09-02","tokens":3},{"startDate":"2026-09-04","tokens":7}]}}),
    );
    let mut baseline = None;
    for flag in [Some("--day"), Some("--month"), Some("--year"), None] {
        let output = tempfile::tempdir().unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_aiUsage"));
        command.args(["chatgpt", "2026-09"]);
        if let Some(flag) = flag {
            command.arg(flag);
        }
        let result = command
            .env("CODEX_HOME", config.path())
            .env("PATH", mock_codex(&config))
            .current_dir(output.path())
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let mut reader = csv::Reader::from_path(output.path().join("usage.csv")).unwrap();
        let mut sums = std::collections::BTreeMap::<(String, String), [u128; 6]>::new();
        for row in reader.records().map(Result::unwrap) {
            let sum = sums
                .entry((row[5].to_string(), row[12].to_string()))
                .or_default();
            for (i, column) in [6, 7, 8, 9, 11].into_iter().enumerate() {
                if !row[column].is_empty() {
                    sum[i] += row[column].parse::<u128>().unwrap();
                }
            }
            if !row[10].is_empty() {
                let (d, f) = row[10].split_once('.').unwrap();
                sum[5] += d.parse::<u128>().unwrap() * 1_000_000_000_000_000
                    + format!("{f:0<15}").parse::<u128>().unwrap();
            }
        }
        assert_eq!(sums.values().map(|s| s[4]).sum::<u128>(), 28);
        if let Some(baseline) = &baseline {
            assert_eq!(&sums, baseline);
        } else {
            baseline = Some(sums);
        }
    }
}

#[test]
fn current_day_later_appends_do_not_dilute_official_total() {
    let _guard = PROCESS_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let config = tempfile::tempdir().unwrap();
    let output = tempfile::tempdir().unwrap();
    let now = chrono::Utc::now();
    let date = now.date_naive();
    let next_midnight = date
        .succ_opt()
        .unwrap()
        .and_hms_opt(0, 0, 0)
        .unwrap()
        .and_utc();
    // Always after the CLI snapshot and on the same UTC date, even near midnight.
    let future = next_midnight - chrono::Duration::nanoseconds(1);
    write_codex_event(
        &config,
        1,
        &(now - chrono::Duration::seconds(1)).to_rfc3339(),
        "gpt-6.1-sol",
        [10, 80, 0, 10],
    );
    write_codex_event(
        &config,
        2,
        &future.to_rfc3339(),
        "gpt-6-luna",
        [100, 800, 0, 100],
    );
    official_response(
        &config,
        json!({"id":1,"result":{"dailyUsageBuckets":[{"startDate":date.to_string(),"tokens":1000}]}}),
    );
    let result = Command::new(env!("CARGO_BIN_EXE_aiUsage"))
        .args(["chatgpt", &date.to_string(), "--day"])
        .env("CODEX_HOME", config.path())
        .env("PATH", mock_codex(&config))
        .current_dir(output.path())
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let mut reader = csv::Reader::from_path(output.path().join("usage.csv")).unwrap();
    let rows = reader.records().map(Result::unwrap).collect::<Vec<_>>();
    assert_eq!(rows.len(), 1);
    assert_eq!(&rows[0][5], "gpt-6.1-sol");
    assert_eq!(&rows[0][11], "1000");
}
