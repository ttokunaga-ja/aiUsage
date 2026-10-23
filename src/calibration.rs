use crate::model::{Event, Provider, Tokens};
use crate::pricing::Pricing;
use anyhow::{Context, Result, bail};
use chrono::{DateTime, NaiveDate, Utc};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Method {
    Log,
    Proportional,
    Unknown,
}

impl Method {
    pub fn name(self) -> &'static str {
        match self {
            Self::Log => "ログ実測",
            Self::Proportional => "公式総量による比例推計",
            Self::Unknown => "内訳不明",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Usage {
    pub timestamp: DateTime<Utc>,
    pub model: String,
    pub tokens: Option<Tokens>,
    pub total: u64,
    pub cost: Option<u128>,
    pub method: Method,
}

pub fn calibrate(
    events: &[Event],
    official: &BTreeMap<NaiveDate, u64>,
    pricing: &Pricing,
) -> Result<Vec<Usage>> {
    let mut by_day: BTreeMap<NaiveDate, Vec<&Event>> = BTreeMap::new();
    for event in events.iter().filter(|event| event.provider == "openai") {
        by_day
            .entry(event.timestamp.date_naive())
            .or_default()
            .push(event);
    }
    for date in official.keys() {
        by_day.entry(*date).or_default();
    }

    let mut result = Vec::with_capacity(events.len() + official.len());
    for (date, day_events) in by_day {
        let Some(&official_total) = official.get(&date) else {
            for event in day_events {
                let total = components(&event.tokens)
                    .into_iter()
                    .try_fold(0u64, |sum, count| sum.checked_add(count))
                    .with_context(|| format!("{date}のログ合計が範囲外です"))?;
                result.push(Usage {
                    timestamp: event.timestamp,
                    model: event.model.clone(),
                    tokens: Some(event.tokens.clone()),
                    total,
                    cost: pricing.cost(Provider::Chatgpt, event),
                    method: Method::Log,
                });
            }
            continue;
        };

        let denominator = day_events
            .iter()
            .flat_map(|event| components(&event.tokens))
            .try_fold(0u128, |sum, count| sum.checked_add(u128::from(count)))
            .with_context(|| format!("{date}の補正前トークン数が範囲外です"))?;
        if denominator == 0 {
            for event in day_events {
                result.push(Usage {
                    timestamp: event.timestamp,
                    model: event.model.clone(),
                    tokens: Some(event.tokens.clone()),
                    total: 0,
                    cost: pricing.cost(Provider::Chatgpt, event),
                    method: Method::Proportional,
                });
            }
            if official_total > 0 {
                result.push(unknown(date, official_total));
            }
            continue;
        }

        let mut adjusted = vec![[0u64; 4]; day_events.len()];
        let mut remainders = Vec::with_capacity(day_events.len().saturating_mul(4));
        let mut assigned = 0u128;
        for (event_index, event) in day_events.iter().enumerate() {
            for (component_index, count) in components(&event.tokens).into_iter().enumerate() {
                if count == 0 {
                    continue;
                }
                // Both factors are u64. Their product always fits in u128.
                let scaled = u128::from(count) * u128::from(official_total);
                let quotient = scaled / denominator;
                adjusted[event_index][component_index] =
                    u64::try_from(quotient).context("比例配分したトークン数が範囲外です")?;
                assigned += quotient;
                remainders.push((scaled % denominator, event_index, component_index));
            }
        }
        let remaining = usize::try_from(u128::from(official_total) - assigned)
            .context("端数の配分数が範囲外です")?;
        remainders.sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
        if remaining > remainders.len() {
            bail!("{date}の比例配分で端数を割り当てられません");
        }
        for (_, event_index, component_index) in remainders.into_iter().take(remaining) {
            adjusted[event_index][component_index] += 1;
        }

        for (event, counts) in day_events.into_iter().zip(adjusted) {
            let tokens = Tokens {
                input: counts[0],
                read: counts[1],
                write: counts[2],
                output: counts[3],
                ..Tokens::default()
            };
            let total = counts
                .into_iter()
                .try_fold(0u64, |sum, count| sum.checked_add(count))
                .with_context(|| format!("{date}の補正後トークン数が範囲外です"))?;
            let adjusted_event = Event {
                tokens: tokens.clone(),
                ..event.clone()
            };
            result.push(Usage {
                timestamp: event.timestamp,
                model: event.model.clone(),
                tokens: Some(tokens),
                total,
                cost: pricing.cost(Provider::Chatgpt, &adjusted_event),
                method: Method::Proportional,
            });
        }
    }
    Ok(result)
}

fn components(tokens: &Tokens) -> [u64; 4] {
    [tokens.input, tokens.read, tokens.write, tokens.output]
}

fn unknown(date: NaiveDate, total: u64) -> Usage {
    Usage {
        timestamp: DateTime::from_naive_utc_and_offset(
            date.and_hms_opt(0, 0, 0).expect("midnight is valid"),
            Utc,
        ),
        model: "内訳不明".into(),
        tokens: None,
        total,
        cost: None,
        method: Method::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Provider;

    fn event(date: &str, model: &str, input: u64, read: u64, write: u64, output: u64) -> Event {
        Event {
            timestamp: date.parse().unwrap(),
            model: model.into(),
            provider: "openai".into(),
            tokens: Tokens {
                input,
                read,
                write,
                output,
                ..Tokens::default()
            },
            context_input: input + read,
            fast: false,
            us_geo: false,
        }
    }

    fn date(value: &str) -> NaiveDate {
        NaiveDate::parse_from_str(value, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn exact_daily_total_across_models_and_separate_components() {
        let events = [
            event("2026-10-12T00:00:00Z", "gpt-6.1-sol", 1, 1, 1, 1),
            event("2026-10-12T01:00:00Z", "gpt-6-luna", 2, 0, 0, 0),
        ];
        let official = BTreeMap::from([(date("2026-10-12"), 11)]);
        let result = calibrate(&events, &official, &Pricing::new()).unwrap();
        assert_eq!(result.len(), 2);
        assert_eq!(result.iter().map(|r| r.total).sum::<u64>(), 11);
        assert_eq!(result[0].tokens.as_ref().unwrap().input, 2);
        assert_eq!(result[0].tokens.as_ref().unwrap().read, 2);
        assert_eq!(result[0].tokens.as_ref().unwrap().write, 2);
        assert_eq!(result[0].tokens.as_ref().unwrap().output, 2);
        assert_eq!(result[1].tokens.as_ref().unwrap().input, 3);
        assert_eq!(result[1].tokens.as_ref().unwrap().read, 0);
        assert_eq!(result[1].method, Method::Proportional);
        assert_eq!(
            result[0].cost,
            Pricing::new().cost(
                Provider::Chatgpt,
                &Event {
                    tokens: result[0].tokens.clone().unwrap(),
                    ..events[0].clone()
                }
            )
        );
    }

    #[test]
    fn each_day_uses_its_own_multiplier() {
        let events = [
            event("2026-10-12T00:00:00Z", "gpt-6.1-sol", 10, 0, 0, 0),
            event("2026-10-13T00:00:00Z", "gpt-6.1-sol", 10, 0, 0, 0),
        ];
        let official = BTreeMap::from([(date("2026-10-12"), 5), (date("2026-10-13"), 30)]);
        let result = calibrate(&events, &official, &Pricing::new()).unwrap();
        assert_eq!(
            result.iter().map(|r| r.total).collect::<Vec<_>>(),
            vec![5, 30]
        );
    }

    #[test]
    fn zero_log_day_preserves_official_total_as_unknown() {
        let events = [event("2026-10-12T00:00:00Z", "gpt-6.1-sol", 0, 0, 0, 0)];
        let official = BTreeMap::from([(date("2026-10-12"), 7), (date("2026-10-13"), 9)]);
        let result = calibrate(&events, &official, &Pricing::new()).unwrap();
        let unknown: Vec<_> = result
            .iter()
            .filter(|r| r.method == Method::Unknown)
            .collect();
        assert_eq!(unknown.len(), 2);
        assert_eq!(unknown.iter().map(|r| r.total).sum::<u64>(), 16);
        assert!(
            unknown
                .iter()
                .all(|r| r.model == "内訳不明" && r.tokens.is_none() && r.cost.is_none())
        );
    }

    #[test]
    fn zero_official_total_keeps_no_positive_tokens() {
        let events = [event("2026-10-12T00:00:00Z", "gpt-6.1-sol", 10, 1, 0, 0)];
        let official = BTreeMap::from([(date("2026-10-12"), 0)]);
        let result = calibrate(&events, &official, &Pricing::new()).unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].total, 0);
        assert_eq!(result[0].tokens.as_ref().unwrap().input, 0);
        assert_eq!(result[0].method, Method::Proportional);
    }

    #[test]
    fn missing_api_date_retains_exact_log_event() {
        let events = [event("2026-10-12T00:00:00Z", "gpt-6.1-sol", 10, 2, 3, 4)];
        let result = calibrate(&events, &BTreeMap::new(), &Pricing::new()).unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].method, Method::Log);
        assert_eq!(result[0].total, 19);
        assert_eq!(result[0].tokens.as_ref().unwrap(), &events[0].tokens);
    }

    #[test]
    fn large_counts_are_exact_without_float_loss_or_u64_denominator_overflow() {
        let events = [
            event("2026-10-12T00:00:00Z", "gpt-6.1-sol", u64::MAX, 0, 0, 0),
            event("2026-10-12T01:00:00Z", "gpt-6.1-sol", 0, 0, 0, u64::MAX),
        ];
        let official = BTreeMap::from([(date("2026-10-12"), u64::MAX)]);
        let result = calibrate(&events, &official, &Pricing::new()).unwrap();
        assert_eq!(
            u128::from(result[0].total) + u128::from(result[1].total),
            u128::from(u64::MAX)
        );
        assert_eq!(result[0].total, (u64::MAX / 2) + 1);
        assert_eq!(result[1].total, u64::MAX / 2);
    }

    #[test]
    fn original_request_context_selects_long_tariff_after_scaling() {
        let mut e = event("2026-10-12T00:00:00Z", "gpt-6.1-sol", 1, 0, 0, 0);
        e.context_input = 272_001;
        let result = calibrate(
            &[e.clone()],
            &BTreeMap::from([(date("2026-10-12"), 2)]),
            &Pricing::new(),
        )
        .unwrap();
        let adjusted = Event {
            tokens: result[0].tokens.clone().unwrap(),
            ..e
        };
        assert_eq!(
            result[0].cost,
            Pricing::new().cost(Provider::Chatgpt, &adjusted)
        );
        let short = Event {
            context_input: 1,
            ..adjusted
        };
        assert_ne!(
            result[0].cost,
            Pricing::new().cost(Provider::Chatgpt, &short)
        );
    }

    #[test]
    fn unknown_model_is_not_assigned_an_invented_price() {
        let events = [event("2026-10-12T00:00:00Z", "future-model", 2, 1, 0, 1)];
        let result = calibrate(
            &events,
            &BTreeMap::from([(date("2026-10-12"), 8)]),
            &Pricing::new(),
        )
        .unwrap();
        assert_eq!(result[0].total, 8);
        assert_eq!(result[0].method, Method::Proportional);
        assert_eq!(result[0].cost, None);
    }

    #[test]
    fn official_total_is_allocated_only_to_openai_provider() {
        let openai = event("2026-10-12T00:00:00Z", "gpt-6.1-sol", 10, 0, 0, 0);
        let mut third_party = event("2026-10-12T01:00:00Z", "glm-5.3", 10_000, 0, 0, 0);
        third_party.provider = "zai".into();
        let result = calibrate(
            &[openai, third_party],
            &BTreeMap::from([(date("2026-10-12"), 20)]),
            &Pricing::new(),
        )
        .unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].model, "gpt-6.1-sol");
        assert_eq!(result[0].total, 20);
    }

    #[test]
    fn official_only_day_with_third_party_log_remains_unknown() {
        let mut third_party = event("2026-10-12T01:00:00Z", "glm-5.3", 100, 0, 0, 0);
        third_party.provider = "zai".into();
        let result = calibrate(
            &[third_party],
            &BTreeMap::from([(date("2026-10-12"), 20)]),
            &Pricing::new(),
        )
        .unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].model, "内訳不明");
        assert_eq!(result[0].total, 20);
        assert_eq!(result[0].method, Method::Unknown);
    }
}
