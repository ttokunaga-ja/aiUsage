mod agy;
mod calibration;
mod model;
mod official;
mod parsers;
mod period;
mod pricing;
mod uninstall;
mod update;

use anyhow::{Context, Result, bail};
use calibration::Method;
use chrono::Utc;
use clap::Parser;
use model::{Provider, Tokens};
use period::{Bucket, Cli, Command as UsageCommand, Period};
use pricing::Pricing;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

const OUTPUT: &str = "usage.csv";
const HEADER: [&str; 13] = [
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
    "算定方法",
];

#[derive(Default)]
struct Row {
    tokens: Tokens,
    total: u64,
    cost: u128,
    unpriced: bool,
}

fn roots(provider: Provider) -> Result<Vec<PathBuf>> {
    let home = dirs::home_dir().context("ホームディレクトリを取得できません")?;
    let env_path = |name: &str, fallback: PathBuf| -> Result<PathBuf> {
        match env::var_os(name) {
            Some(value) if value.is_empty() => bail!("{name}が空です"),
            Some(value) => Ok(PathBuf::from(value)),
            None => Ok(fallback),
        }
    };
    Ok(match provider {
        Provider::Agy => {
            vec![env_path("AGY_HOME", home.join(".gemini/antigravity-cli"))?.join("conversations")]
        }
        Provider::Claude => {
            vec![env_path("CLAUDE_CONFIG_DIR", home.join(".claude"))?.join("projects")]
        }
        Provider::Chatgpt => {
            let base = env_path("CODEX_HOME", home.join(".codex"))?;
            vec![base.join("sessions"), base.join("archived_sessions")]
        }
    })
}

fn fingerprint(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if !meta.file_type().is_file() {
                bail!("{}は通常ファイルではありません", path.display());
            }
            Ok(Some(Sha256::digest(fs::read(path)?).to_vec()))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn confirm(path: &Path) -> Result<Option<Vec<u8>>> {
    let original = fingerprint(path)?;
    if original.is_some() {
        eprint!(
            "警告: {}は既に存在します。上書きしますか？ [y/N]: ",
            path.display()
        );
        io::stderr().flush()?;
        let mut answer = String::new();
        io::stdin().read_line(&mut answer)?;
        if !matches!(answer.trim().to_lowercase().as_str(), "y" | "yes" | "はい") {
            bail!("出力を中止しました。既存ファイルは変更していません");
        }
    }
    Ok(original)
}

fn add_tokens(to: &mut Tokens, from: &Tokens) -> Result<()> {
    to.input = to
        .input
        .checked_add(from.input)
        .context("通常入力の合計が範囲外です")?;
    to.read = to
        .read
        .checked_add(from.read)
        .context("キャッシュ読込の合計が範囲外です")?;
    to.write = to
        .write
        .checked_add(from.write)
        .context("キャッシュ書込の合計が範囲外です")?;
    to.output = to
        .output
        .checked_add(from.output)
        .context("出力の合計が範囲外です")?;
    Ok(())
}

fn save(
    path: &Path,
    original: Option<Vec<u8>>,
    provider: Provider,
    period: &Period,
    rows: &BTreeMap<(Bucket, String, Method), Row>,
) -> Result<()> {
    let mut temporary =
        tempfile::NamedTempFile::new_in(path.parent().context("出力先が無効です")?)?;
    {
        let mut writer = csv::WriterBuilder::new()
            .terminator(csv::Terminator::CRLF)
            .from_writer(temporary.as_file_mut());
        writer.write_record(HEADER)?;
        for ((bucket, model, method), row) in rows {
            writer.write_record([
                match provider {
                    Provider::Agy => "agy",
                    Provider::Claude => "claude",
                    Provider::Chatgpt => "chatgpt",
                }
                .into(),
                period.grouping.name().into(),
                bucket.label.clone(),
                period.csv_datetime(bucket.start),
                period.csv_datetime(bucket.end),
                model.clone(),
                if *method == Method::Unknown {
                    String::new()
                } else {
                    row.tokens.input.to_string()
                },
                if *method == Method::Unknown {
                    String::new()
                } else {
                    row.tokens.read.to_string()
                },
                if *method == Method::Unknown {
                    String::new()
                } else {
                    row.tokens.write.to_string()
                },
                if *method == Method::Unknown {
                    String::new()
                } else {
                    row.tokens.output.to_string()
                },
                if row.unpriced {
                    String::new()
                } else {
                    pricing::usd(row.cost)
                },
                row.total.to_string(),
                method.name().into(),
            ])?;
        }
        writer.flush()?;
    }
    temporary.as_file().sync_all()?;
    if fingerprint(path)? != original {
        bail!(
            "集計中に{}が変更されました。上書きを中止します",
            path.display()
        );
    }
    if original.is_some() {
        temporary.persist(path).map_err(|e| e.error)?;
    } else {
        temporary.persist_noclobber(path).map_err(|e| e.error)?;
    }
    Ok(())
}

fn run() -> Result<()> {
    let (provider, args) = match Cli::parse().command {
        UsageCommand::Agy(args) => (Provider::Agy, args),
        UsageCommand::Claude(args) => (Provider::Claude, args),
        UsageCommand::Chatgpt(args) => (Provider::Chatgpt, args),
        UsageCommand::Update => return update::run(),
        UsageCommand::Uninstall => {
            return uninstall::run(
                "aiUsage",
                "CSV・保存ログ・設定・PATH・共有binフォルダは残ります。",
            );
        }
    };
    let mut period = Period::from_args(&args, Utc::now(), provider)?;
    let paths = roots(provider)?;
    let output = env::current_dir()?.join(OUTPUT);
    let original = confirm(&output)?;
    if provider == Provider::Claude && !paths.iter().any(|p| p.exists()) {
        bail!(
            "保存ログが見つかりません: {}",
            paths
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    let official = if provider == Provider::Chatgpt {
        eprintln!("公式APIの日別総量を取得しています…");
        Some(official::read_daily_usage().context("公式総量を取得できません。対応するCodex CLIと、対象アカウントのログイン状態を確認してください")?)
    } else {
        None
    };
    if official.is_some() {
        period = Period::from_args(&args, Utc::now(), provider)?;
    }
    eprintln!("保存ログを読み取っています…");
    let mut scan = parsers::scan(provider, &paths)?;
    if scan.unstable > 0 {
        bail!(
            "読み取り中に{}件のログが変更されました。ログの更新が止まってから再実行してください",
            scan.unstable
        );
    }
    if provider == Provider::Claude && scan.files == 0 {
        bail!("JSONL形式の保存ログが見つかりません");
    }
    // Ignore appends later than this snapshot before computing a daily denominator.
    scan.events.retain(|event| event.timestamp < period.end);
    let pricing = Pricing::new();
    let mut rows = BTreeMap::<(Bucket, String, Method), Row>::new();
    let usages = if let Some(official) = official {
        let excluded = scan
            .events
            .iter()
            .filter(|e| e.provider != "openai" && period.includes(e.timestamp))
            .count();
        if excluded > 0 {
            eprintln!(
                "警告: OpenAI以外のプロバイダーの利用記録{excluded}件は公式APIの対象外として除外します"
            );
        }
        eprintln!("モデル別内訳・金額は、取得ログの構成比から推計します。");
        calibration::calibrate(&scan.events, &official, &pricing)?
    } else {
        scan.events
            .iter()
            .map(|event| {
                let total = [
                    event.tokens.input,
                    event.tokens.read,
                    event.tokens.write,
                    event.tokens.output,
                ]
                .into_iter()
                .try_fold(0u64, |sum, n| sum.checked_add(n))
                .context("総トークンが範囲外です")?;
                Ok(calibration::Usage {
                    timestamp: event.timestamp,
                    model: event.model.clone(),
                    tokens: Some(event.tokens.clone()),
                    total,
                    cost: pricing.cost(provider, event),
                    method: Method::Log,
                })
            })
            .collect::<Result<Vec<_>>>()?
    };
    let earliest = usages.iter().map(|e| e.timestamp).min();
    let mut log_days = std::collections::BTreeSet::new();
    for usage in usages
        .iter()
        .filter(|e| period.includes(e.timestamp) && e.total > 0)
    {
        let bucket = period.bucket(usage.timestamp, earliest.context("利用日時がありません")?)?;
        let row = rows
            .entry((bucket, usage.model.clone(), usage.method))
            .or_default();
        if let Some(tokens) = &usage.tokens {
            add_tokens(&mut row.tokens, tokens)?;
        }
        row.total = row
            .total
            .checked_add(usage.total)
            .context("総トークンの合計が範囲外です")?;
        match usage.cost {
            Some(cost) => {
                row.cost = row
                    .cost
                    .checked_add(cost)
                    .context("API参考換算が範囲外です")?
            }
            None => row.unpriced = true,
        }
        if provider == Provider::Chatgpt && usage.method == Method::Log {
            log_days.insert(usage.timestamp.date_naive());
        }
    }
    if !log_days.is_empty() {
        eprintln!(
            "警告: 公式APIに日別値がない{}日分はログ実測のまま出力します",
            log_days.len()
        );
    }
    save(&output, original, provider, &period, &rows)?;
    if scan.malformed > 0 || scan.excluded > 0 {
        eprintln!(
            "警告: 解析できない行{}件、利用量を確定できず除外した記録{}件",
            scan.malformed, scan.excluded
        );
    }
    let unpriced: std::collections::BTreeSet<_> = rows
        .iter()
        .filter(|((_, _, method), r)| r.unpriced && *method != Method::Unknown)
        .map(|((_, m, _), _)| m.as_str())
        .collect();
    if !unpriced.is_empty() {
        eprintln!(
            "警告: 単価・キャッシュTTLなどを確定できないためAPI参考換算USDを空欄にしたモデル: {}",
            unpriced.into_iter().collect::<Vec<_>>().join(", ")
        );
    }
    if rows.is_empty() {
        eprintln!("指定期間の利用記録はありません。CSVはヘッダーのみです");
    }
    println!("{}", output.display());
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("エラー: {error:#}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn save_numeric_columns_csv_escaping_and_refuse_changed_destination() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(OUTPUT);
        let period = Period {
            start: Some("2026-09-01T00:00:00Z".parse().unwrap()),
            end: "2026-10-01T00:00:00Z".parse().unwrap(),
            grouping: period::Grouping::Total,
            offset: chrono::FixedOffset::east_opt(9 * 3600).unwrap(),
        };
        let bucket = period
            .bucket(period.start.unwrap(), period.start.unwrap())
            .unwrap();
        let mut rows = BTreeMap::new();
        rows.insert(
            (bucket.clone(), "model,\"quoted\"\nline".into(), Method::Log),
            Row {
                tokens: Tokens {
                    input: 123,
                    read: 456,
                    write: 78,
                    output: 9,
                    ..Tokens::default()
                },
                total: 666,
                cost: 100_000_000_000_000,
                unpriced: false,
            },
        );
        rows.insert(
            (bucket, "unpriced".into(), Method::Log),
            Row {
                unpriced: true,
                ..Row::default()
            },
        );
        save(&path, None, Provider::Claude, &period, &rows).unwrap();
        let mut reader = csv::Reader::from_path(&path).unwrap();
        assert_eq!(reader.headers().unwrap().iter().collect::<Vec<_>>(), HEADER);
        let records: Vec<_> = reader.records().map(Result::unwrap).collect();
        assert_eq!(records.len(), 2);
        assert_eq!(&records[0][5], "model,\"quoted\"\nline");
        assert_eq!(&records[0][6], "123");
        assert_eq!(&records[0][10], "0.1");
        assert_eq!(&records[1][10], "");
        let before = fingerprint(&path).unwrap();
        fs::write(&path, "changed").unwrap();
        assert!(save(&path, before, Provider::Claude, &period, &rows).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "changed");
    }
}
