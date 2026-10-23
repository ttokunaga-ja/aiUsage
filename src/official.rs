use anyhow::{Context, Result, bail};
use chrono::NaiveDate;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_secs(30);
const MAX_LINE_BYTES: usize = 4 * 1024 * 1024;

/// Read the signed-in Codex account's daily token totals from the app server.
/// This deliberately does not fall back to local logs when the official count
/// cannot be obtained.
pub fn read_daily_usage() -> Result<BTreeMap<NaiveDate, u64>> {
    read_from_program(codex_program()?, TIMEOUT)
}

#[cfg(windows)]
fn codex_program() -> Result<std::path::PathBuf> {
    // CreateProcess can execute native .exe files directly. Requiring the native
    // executable also avoids interpreting an npm .cmd shim through a shell.
    let path = std::env::var_os("PATH").context("PATHを取得できません")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join("codex.exe");
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    bail!(
        "Codexの実行ファイル codex.exe がPATHに見つかりません。Codex CLIをインストールしてください"
    )
}

#[cfg(not(windows))]
fn codex_program() -> Result<std::ffi::OsString> {
    Ok("codex".into())
}

struct RunningChild(Child);

impl Drop for RunningChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

enum Line {
    Data(Vec<u8>),
    Eof,
    TooLong,
    Io,
}

fn read_bounded_line<R: BufRead>(reader: &mut R) -> Line {
    let mut data = Vec::new();
    loop {
        let buffer = match reader.fill_buf() {
            Ok(buffer) => buffer,
            Err(_) => return Line::Io,
        };
        if buffer.is_empty() {
            return if data.is_empty() { Line::Eof } else { Line::Io };
        }
        let newline = buffer.iter().position(|&byte| byte == b'\n');
        let len = newline.map_or(buffer.len(), |index| index + 1);
        if data.len().saturating_add(len) > MAX_LINE_BYTES {
            return Line::TooLong;
        }
        data.extend_from_slice(&buffer[..len]);
        reader.consume(len);
        if newline.is_some() {
            return Line::Data(data);
        }
    }
}

fn write_message(writer: &mut impl Write, message: Value) -> Result<()> {
    serde_json::to_writer(&mut *writer, &message).context("Codexへの要求を作成できません")?;
    writer
        .write_all(b"\n")
        .context("Codexへ要求を送信できません")?;
    writer.flush().context("Codexへ要求を送信できません")
}

fn wait_response(rx: &Receiver<Line>, id: u64, deadline: Instant) -> Result<Value> {
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            bail!("Codexの公式利用量APIが時間内に応答しませんでした")
        }
        let line = match rx.recv_timeout(remaining) {
            Ok(Line::Data(line)) => line,
            Ok(Line::TooLong) => bail!("Codexの公式利用量API応答が大きすぎます"),
            Ok(Line::Io | Line::Eof) | Err(RecvTimeoutError::Disconnected) => {
                bail!("Codexの公式利用量APIの接続が終了しました")
            }
            Err(RecvTimeoutError::Timeout) => {
                bail!("Codexの公式利用量APIが時間内に応答しませんでした")
            }
        };
        let response: Value =
            serde_json::from_slice(&line).context("Codexの公式利用量API応答を解析できません")?;
        let object = response
            .as_object()
            .context("Codexの公式利用量API応答が無効です")?;
        match object.get("id") {
            None => continue, // Notifications may arrive between responses.
            Some(Value::Number(number)) if number.as_u64() == Some(id) => {
                if object.contains_key("error") {
                    // Error bodies can contain account or request details.
                    bail!("Codexの公式利用量APIが要求を拒否しました")
                }
                return object
                    .get("result")
                    .cloned()
                    .context("Codexの公式利用量APIに結果がありません");
            }
            _ => bail!("Codexの公式利用量APIから予期しない応答を受け取りました"),
        }
    }
}

fn read_from_program(
    program: impl AsRef<std::ffi::OsStr>,
    timeout: Duration,
) -> Result<BTreeMap<NaiveDate, u64>> {
    let mut child = RunningChild(
        Command::new(program)
            .args(["app-server", "--listen", "stdio://"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("Codex CLIを起動できません。Codex CLIとログイン状態を確認してください")?,
    );
    let mut stdin = child.0.stdin.take().context("Codexへの入力を開けません")?;
    let stdout = child
        .0
        .stdout
        .take()
        .context("Codexからの出力を開けません")?;
    let (tx, rx) = mpsc::sync_channel::<Line>(8);
    thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        loop {
            let line = read_bounded_line(&mut reader);
            let done = !matches!(line, Line::Data(_));
            if tx.send(line).is_err() || done {
                break;
            }
        }
    });

    let deadline = Instant::now() + timeout;
    write_message(
        &mut stdin,
        json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{
            "clientInfo":{"name":"aiUsage","version":env!("CARGO_PKG_VERSION")},
            "capabilities":{}
        }}),
    )?;
    let _ = wait_response(&rx, 0, deadline)?;
    write_message(&mut stdin, json!({"jsonrpc":"2.0","method":"initialized"}))?;
    write_message(
        &mut stdin,
        json!({"jsonrpc":"2.0","id":1,"method":"account/usage/read","params":{}}),
    )?;
    let response = wait_response(&rx, 1, deadline)?;
    drop(stdin);
    parse_daily_usage(&response)
}

fn parse_daily_usage(result: &Value) -> Result<BTreeMap<NaiveDate, u64>> {
    let buckets = result
        .get("dailyUsageBuckets")
        .and_then(Value::as_array)
        .context("Codexの公式利用量APIに日別利用量がありません")?;
    let mut daily = BTreeMap::new();
    for bucket in buckets {
        let date_text = bucket
            .get("startDate")
            .and_then(Value::as_str)
            .context("Codexの公式利用量APIの日付が無効です")?;
        let date = NaiveDate::parse_from_str(date_text, "%Y-%m-%d")
            .context("Codexの公式利用量APIの日付が無効です")?;
        if date.format("%Y-%m-%d").to_string() != date_text {
            bail!("Codexの公式利用量APIの日付が無効です")
        }
        let tokens = bucket
            .get("tokens")
            .and_then(Value::as_u64)
            .context("Codexの公式利用量APIのトークン数が無効です")?;
        if daily.insert(date, tokens).is_some() {
            bail!("Codexの公式利用量APIの日付が重複しています")
        }
    }
    Ok(daily)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_all_daily_buckets_without_silently_coercing_values() {
        let cases = [
            (json!({"dailyUsageBuckets":[]}), true),
            (
                json!({"dailyUsageBuckets":[{"startDate":"2026-10-01","tokens":0}]}),
                true,
            ),
            (json!({"dailyUsageBuckets":null}), false),
            (json!({}), false),
            (
                json!({"dailyUsageBuckets":[{"startDate":"2026-10-01","tokens":-1}]}),
                false,
            ),
            (
                json!({"dailyUsageBuckets":[{"startDate":"2026-10-01","tokens":1.5}]}),
                false,
            ),
            (
                json!({"dailyUsageBuckets":[{"startDate":"2026-2-01","tokens":1}]}),
                false,
            ),
            (
                json!({"dailyUsageBuckets":[{"startDate":"2026-02-30","tokens":1}]}),
                false,
            ),
            (
                json!({"dailyUsageBuckets":[{"startDate":"2026-10-01","tokens":1},{"startDate":"2026-10-01","tokens":2}]}),
                false,
            ),
        ];
        for (body, valid) in cases {
            assert_eq!(parse_daily_usage(&body).is_ok(), valid, "{body}");
        }
    }

    #[test]
    fn accepts_out_of_order_unique_dates() {
        let result = parse_daily_usage(&json!({"dailyUsageBuckets":[
            {"startDate":"2026-10-02","tokens":2},
            {"startDate":"2026-10-01","tokens":1}
        ]}))
        .unwrap();
        assert_eq!(result.values().copied().collect::<Vec<_>>(), vec![1, 2]);
    }

    #[test]
    fn rejects_large_unterminated_lines() {
        let input = vec![b'a'; MAX_LINE_BYTES + 1];
        assert!(matches!(
            read_bounded_line(&mut std::io::Cursor::new(input)),
            Line::TooLong
        ));
    }

    #[test]
    fn skips_notifications_and_fails_on_rpc_errors() {
        let (tx, rx) = mpsc::sync_channel(2);
        tx.send(Line::Data(b"{\"method\":\"account/updated\"}\n".to_vec()))
            .unwrap();
        tx.send(Line::Data(
            b"{\"id\":1,\"result\":{\"dailyUsageBuckets\":[]}}\n".to_vec(),
        ))
        .unwrap();
        assert!(wait_response(&rx, 1, Instant::now() + Duration::from_secs(1)).is_ok());

        let (tx, rx) = mpsc::sync_channel(1);
        tx.send(Line::Data(
            b"{\"id\":1,\"error\":{\"message\":\"private detail\"}}\n".to_vec(),
        ))
        .unwrap();
        let error = wait_response(&rx, 1, Instant::now() + Duration::from_secs(1))
            .unwrap_err()
            .to_string();
        assert!(!error.contains("private detail"));
    }

    #[test]
    fn response_wait_has_a_deadline_even_with_an_open_channel() {
        let (_tx, rx) = mpsc::sync_channel(1);
        let start = Instant::now();
        assert!(wait_response(&rx, 1, start + Duration::from_millis(20)).is_err());
        assert!(start.elapsed() < Duration::from_secs(1));
    }
}
