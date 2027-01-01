//! Antigravity CLI stores the same usage on a step and its generation.
//! Count only steps. Use generation records solely to recover the model slug.
use crate::model::{Event, Scan, Tokens};
use agy_proto::usage::{UsageMetadata, decode_gen_metadata_anchors, decode_step_metadata};
use anyhow::{Context, Result, bail};
use chrono::DateTime;
use rusqlite::{Connection, OpenFlags};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
};

fn response(u: &UsageMetadata) -> Option<&str> {
    u.response_id.as_deref().or(u.message_id.as_deref())
}

pub fn scan(dir: &Path) -> Result<Scan> {
    let mut result = Scan::default();
    let mut seen = HashSet::new();
    for entry in
        fs::read_dir(dir).with_context(|| format!("AGYの保存先を開けません: {}", dir.display()))?
    {
        let entry = entry?;
        let path = entry.path();
        if !entry.file_type()?.is_file() || path.extension().is_none_or(|ext| ext != "db") {
            continue;
        }
        let mut conn = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let tx = conn.transaction()?;
        let mut models = HashMap::new();
        let mut generations = tx.prepare("SELECT data FROM gen_metadata WHERE data IS NOT NULL")?;
        let mut records = generations.query([])?;
        while let Some(row) = records.next()? {
            for anchor in decode_gen_metadata_anchors(row.get_ref(0)?.as_blob()?) {
                if let (Some(id), Some(model)) =
                    (anchor.usage.as_ref().and_then(response), anchor.model_slug)
                {
                    models.insert(id.to_owned(), model);
                }
            }
        }
        let mut steps = tx.prepare("SELECT metadata FROM steps WHERE metadata IS NOT NULL")?;
        let mut records = steps.query([])?;
        while let Some(row) = records.next()? {
            let step = decode_step_metadata(row.get_ref(0)?.as_blob()?);
            let time = step
                .best_timestamp_ms()
                .and_then(DateTime::from_timestamp_millis);
            let Some(u) = step.usage else { continue };
            let Some(timestamp) = time else {
                result.excluded += 1;
                continue;
            };
            let id = response(&u);
            if let Some(id) = id
                && !seen.insert(id.to_owned())
            {
                result.duplicates += 1;
                continue;
            }
            let model = id
                .and_then(|k| models.remove(k))
                .or(step.generator_model)
                .unwrap_or_else(|| {
                    u.model_enum
                        .map_or_else(|| "unknown".into(), |n| format!("model-{n}"))
                });
            let tokens = Tokens {
                input: u.new_input_tokens,
                read: u.cache_read_tokens,
                write: u.cache_write_tokens.unwrap_or_default(),
                output: u.total_output_tokens,
                ..Default::default()
            };
            let context_input = tokens
                .input
                .checked_add(tokens.read)
                .and_then(|n| n.checked_add(tokens.write))
                .context("AGYの入力合計が範囲外です")?;
            result.events.push(Event {
                timestamp,
                model,
                provider: "agy".into(),
                tokens,
                fast: false,
                us_geo: false,
                context_input,
            });
        }
        result.files += 1;
    }
    if result.files == 0 {
        bail!("AGYの会話DBが見つかりません: {}", dir.display());
    }
    Ok(result)
}
