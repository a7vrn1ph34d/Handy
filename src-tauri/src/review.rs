//! Fork: automatic review of transcriptions by an LLM.
//!
//! Dictations made close together are usually about one subject, so they are
//! reviewed as a batch: a word misheard in one sentence (大方星, 原成) is
//! often plain from the sentences around it (大模型, 远程). The LLM only
//! proposes "wrong → right" fixes; they are shown in History and change
//! nothing until the user accepts one, which then counts as a correction and
//! feeds the learned suggestions (see [`crate::corrections`]).

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use log::{debug, info, warn};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, Manager};

use crate::managers::history::HistoryManager;
use crate::settings::{get_settings, AppSettings};

/// A likely misrecognition in one history entry.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Hash, Type)]
pub struct ReviewIssue {
    pub entry_id: i64,
    pub wrong: String,
    pub right: String,
}

/// One entry as the review sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewText {
    pub id: i64,
    pub timestamp: i64,
    /// The text as it now reads (the user's correction, if any).
    pub text: String,
    /// Corrected by the user: context only, never flagged.
    pub corrected: bool,
    pub reviewed: bool,
}

/// Dictations further apart than this start a new batch.
pub const SESSION_GAP_SECS: i64 = 15 * 60;
/// Most entries sent in one request.
pub const MAX_BATCH: usize = 25;
/// Longest "wrong" or "right" accepted; longer ones are rewrites.
const MAX_SPAN_CHARS: usize = 20;
/// Quiet time after a dictation before the automatic review runs, so a
/// burst of dictations is reviewed once, with all of them as context.
const AUTO_REVIEW_DELAY: Duration = Duration::from_secs(15);
/// How far back the automatic review looks for context.
const AUTO_REVIEW_WINDOW_SECS: i64 = 30 * 60;

const SYSTEM_PROMPT: &str = "You check the output of a speech-to-text (ASR) \
model. The user message lists sentences one person dictated in a row, \
numbered in time order; they are usually about the same subject. The text may \
be Chinese, English or both.\n\
Find words the ASR misheard: replaced by something that sounds the same or \
similar but makes no sense here. Use the surrounding sentences to work out \
what was really said. Report only errors you are confident about. Spoken \
style, filler words, imperfect grammar and punctuation are not errors; do not \
rephrase, summarise or translate.\n\
\"wrong\" must be copied exactly from the sentence and be as short as \
possible (only the misheard word). \"right\" is what was said.\n\
Answer with JSON only: {\"issues\":[{\"id\":<number>,\"wrong\":\"...\",\
\"right\":\"...\",\"confidence\":\"high|medium|low\"}]}, or {\"issues\":[]} \
when nothing is wrong.";

/// Splits entries (oldest first) into batches of dictations made close
/// together, at most [`MAX_BATCH`] each.
pub fn sessions(entries: &[ReviewText]) -> Vec<&[ReviewText]> {
    let mut out = Vec::new();
    let mut start = 0;
    for i in 1..=entries.len() {
        let split = i == entries.len()
            || entries[i].timestamp - entries[i - 1].timestamp > SESSION_GAP_SECS
            || i - start == MAX_BATCH;
        if split {
            if i > start {
                out.push(&entries[start..i]);
            }
            start = i;
        }
    }
    out
}

/// The user message: one numbered line per entry. Numbers are positions in
/// `batch` counted from 1, not database ids.
pub fn build_user_prompt(batch: &[ReviewText], custom_words: &[String]) -> String {
    let mut out = String::new();
    let words: Vec<&str> = custom_words
        .iter()
        .map(|w| w.trim())
        .filter(|w| !w.is_empty())
        .collect();
    if !words.is_empty() {
        out.push_str("Words and names this person often uses: ");
        out.push_str(&words.join(", "));
        out.push_str("\n\n");
    }
    for (i, entry) in batch.iter().enumerate() {
        let line = entry.text.replace(['\r', '\n'], " ");
        out.push_str(&format!("[{}] {}\n", i + 1, line.trim()));
    }
    out
}

#[derive(Deserialize)]
struct RawResponse {
    #[serde(default)]
    issues: Vec<RawIssue>,
}

#[derive(Deserialize)]
struct RawIssue {
    id: serde_json::Value,
    #[serde(default)]
    wrong: String,
    #[serde(default)]
    right: String,
    #[serde(default)]
    confidence: Option<String>,
}

fn core(s: &str) -> String {
    s.chars()
        .filter(|&c| c.is_alphanumeric() || crate::chinese_script::is_han(c))
        .flat_map(char::to_lowercase)
        .collect()
}

/// The issues in the model's answer that hold up: the number names an entry
/// of `batch` the user hasn't corrected, `wrong` really is in its text, and
/// the change is a word, not punctuation or a rewrite.
pub fn parse_issues(answer: &str, batch: &[ReviewText]) -> Vec<ReviewIssue> {
    // Tolerate a code fence or words around the JSON object.
    let (Some(start), Some(end)) = (answer.find('{'), answer.rfind('}')) else {
        return Vec::new();
    };
    if end < start {
        return Vec::new();
    }
    let Ok(raw) = serde_json::from_str::<RawResponse>(&answer[start..=end]) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for issue in raw.issues {
        if issue.confidence.as_deref() == Some("low") {
            continue;
        }
        let index = match &issue.id {
            serde_json::Value::Number(n) => n.as_u64(),
            serde_json::Value::String(s) => s.trim().trim_matches(['[', ']']).parse().ok(),
            _ => None,
        };
        let Some(entry) = index
            .and_then(|i| usize::try_from(i).ok())
            .and_then(|i| i.checked_sub(1))
            .and_then(|i| batch.get(i))
        else {
            continue;
        };
        let wrong = issue.wrong.trim().to_string();
        let right = issue.right.trim().to_string();
        if entry.corrected
            || wrong.is_empty()
            || right.is_empty()
            || wrong.chars().count() > MAX_SPAN_CHARS
            || right.chars().count() > MAX_SPAN_CHARS
            || !entry.text.contains(&wrong)
            || core(&wrong) == core(&right)
        {
            continue;
        }
        let found = ReviewIssue {
            entry_id: entry.id,
            wrong,
            right,
        };
        if seen.insert(found.clone()) {
            out.push(found);
        }
    }
    out
}

/// Asks the configured model about one batch.
async fn ask(settings: &AppSettings, batch: &[ReviewText]) -> Result<Vec<ReviewIssue>, String> {
    let config = &settings.auto_review;
    let provider = settings
        .post_process_providers
        .iter()
        .find(|p| p.id == config.provider_id)
        .ok_or_else(|| format!("Provider '{}' is missing from settings", config.provider_id))?;
    let api_key = settings
        .post_process_api_keys
        .get(&config.provider_id)
        .map(|k| k.trim().to_string())
        .unwrap_or_default();
    if api_key.is_empty() && provider.id != "custom" {
        return Err(format!("No {} API key is set", provider.label));
    }
    let model = config.model.trim();
    if model.is_empty() {
        return Err("No review model is set".to_string());
    }
    let answer = crate::llm_client::send_chat_completion_with_schema(
        provider,
        api_key,
        model,
        build_user_prompt(batch, &settings.custom_words),
        Some(SYSTEM_PROMPT.to_string()),
        None,
        true,
    )
    .await?
    .unwrap_or_default();
    Ok(parse_issues(&answer, batch))
}

/// Reviews every batch in `entries` (oldest first) that holds an entry not
/// reviewed yet, stores what is found and returns how many new issues.
async fn review_entries(app: &AppHandle, entries: &[ReviewText]) -> Result<usize, String> {
    let settings = get_settings(app);
    let hm = Arc::clone(&app.state::<Arc<HistoryManager>>());
    let mut added = 0;
    for batch in sessions(entries) {
        if batch.iter().all(|e| e.reviewed || e.corrected) {
            continue;
        }
        let issues = ask(&settings, batch).await?;
        added += hm.add_review_issues(&issues).map_err(|e| e.to_string())?;
        let ids: Vec<i64> = batch.iter().map(|e| e.id).collect();
        hm.mark_reviewed(&ids).map_err(|e| e.to_string())?;
        debug!(
            "Reviewed {} history entries, {} issue(s)",
            batch.len(),
            issues.len()
        );
    }
    Ok(added)
}

/// Reviews the last `count` dictations that were not reviewed yet, with
/// their neighbours as context. Returns how many new issues were found.
pub async fn review_history(app: &AppHandle, count: usize) -> Result<usize, String> {
    let hm = Arc::clone(&app.state::<Arc<HistoryManager>>());
    let entries = hm.review_texts(None, count).map_err(|e| e.to_string())?;
    let added = review_entries(app, &entries).await?;
    info!("Reviewed recent history: {added} new issue(s)");
    Ok(added)
}

static PENDING: AtomicU64 = AtomicU64::new(0);

/// Called after a dictation is saved: once no other dictation has followed
/// for [`AUTO_REVIEW_DELAY`], reviews the recent ones if the user turned
/// automatic review on.
pub fn schedule(app: &AppHandle) {
    if !get_settings(app).auto_review.enabled {
        return;
    }
    let ticket = PENDING.fetch_add(1, Ordering::SeqCst) + 1;
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("auto-review".into())
        .spawn(move || {
            std::thread::sleep(AUTO_REVIEW_DELAY);
            // A later dictation re-arms the wait and reviews this one too,
            // with more context.
            if PENDING.load(Ordering::SeqCst) != ticket {
                return;
            }
            if !get_settings(&app).auto_review.enabled {
                return;
            }
            let since = chrono::Utc::now().timestamp() - AUTO_REVIEW_WINDOW_SECS;
            let hm = Arc::clone(&app.state::<Arc<HistoryManager>>());
            let entries = match hm.review_texts(Some(since), MAX_BATCH) {
                Ok(entries) => entries,
                Err(e) => {
                    warn!("Automatic review could not read history: {e}");
                    return;
                }
            };
            match tauri::async_runtime::block_on(review_entries(&app, &entries)) {
                Ok(added) => debug!("Automatic review: {added} new issue(s)"),
                Err(e) => warn!("Automatic review failed: {e}"),
            }
        });
    if let Err(e) = spawned {
        warn!("Could not start the automatic review: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: i64, timestamp: i64, text: &str) -> ReviewText {
        ReviewText {
            id,
            timestamp,
            text: text.to_string(),
            corrected: false,
            reviewed: false,
        }
    }

    fn issue(entry_id: i64, wrong: &str, right: &str) -> ReviewIssue {
        ReviewIssue {
            entry_id,
            wrong: wrong.to_string(),
            right: right.to_string(),
        }
    }

    #[test]
    fn sessions_split_on_long_gaps_and_size() {
        let mut entries = vec![
            entry(1, 0, "a"),
            entry(2, 60, "b"),
            entry(3, 60 + SESSION_GAP_SECS + 1, "c"),
        ];
        let lens: Vec<usize> = sessions(&entries).iter().map(|s| s.len()).collect();
        assert_eq!(lens, vec![2, 1]);

        entries = (0..(MAX_BATCH as i64 + 3))
            .map(|i| entry(i, i, "x"))
            .collect();
        let lens: Vec<usize> = sessions(&entries).iter().map(|s| s.len()).collect();
        assert_eq!(lens, vec![MAX_BATCH, 3]);
        assert!(sessions(&[]).is_empty());
    }

    #[test]
    fn prompt_numbers_lines_and_lists_custom_words() {
        let batch = [entry(4908, 0, "大方星\n上下门"), entry(4909, 5, "第二句")];
        let prompt = build_user_prompt(&batch, &["会话".into(), " ".into()]);
        assert_eq!(
            prompt,
            "Words and names this person often uses: 会话\n\n[1] 大方星 上下门\n[2] 第二句\n"
        );
        assert_eq!(build_user_prompt(&batch[1..], &[]), "[1] 第二句\n");
    }

    #[test]
    fn issues_are_mapped_to_entries_and_checked() {
        let mut batch = vec![
            entry(4901, 0, "会给原成或者本地模型用吗？"),
            entry(4902, 5, "远程识别错了"),
            entry(
                4908,
                9,
                "大方星是不是可以对整体这一波都能用来做分析，上下门不会差那么远",
            ),
        ];
        batch[1].corrected = true;
        let answer = r#"```json
        {"issues":[
          {"id":1,"wrong":"原成","right":"远程","confidence":"high"},
          {"id":"3","wrong":"大方星","right":"大模型","confidence":"high"},
          {"id":3,"wrong":"上下门","right":"上下文","confidence":"medium"},
          {"id":3,"wrong":"上下门","right":"上下文","confidence":"high"},
          {"id":3,"wrong":"整体","right":"总体","confidence":"low"},
          {"id":2,"wrong":"远程","right":"云端","confidence":"high"},
          {"id":1,"wrong":"不存在","right":"x","confidence":"high"},
          {"id":1,"wrong":"吗？","right":"吗?","confidence":"high"},
          {"id":1,"wrong":"本地","right":"本地","confidence":"high"},
          {"id":9,"wrong":"原成","right":"远程"},
          {"id":0,"wrong":"原成","right":"远程"}
        ]}
        ```"#;
        assert_eq!(
            parse_issues(answer, &batch),
            vec![
                issue(4901, "原成", "远程"),
                issue(4908, "大方星", "大模型"),
                issue(4908, "上下门", "上下文"),
            ]
        );
    }

    /// Asks the real default model about a few known misrecognitions:
    /// `GROQ_API_KEY=... cargo test --lib review::tests::groq_live -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn groq_live() {
        let key = std::env::var("GROQ_API_KEY").expect("GROQ_API_KEY");
        let mut settings = crate::settings::get_default_settings();
        settings
            .post_process_api_keys
            .insert("groq".to_string(), key);
        let batch = [
            entry(1, 0, "我们有机制去把它识别出来吗？还是大模型对照？"),
            entry(2, 10, "会给原成或者本地模型用吗？"),
            entry(3, 15, "远程识别错了"),
            entry(
                4,
                30,
                "大方星是不是可以对整体这一波都能用来做分析，上下门不会差那么远",
            ),
        ];
        let found = tauri::async_runtime::block_on(ask(&settings, &batch)).expect("request");
        println!("{found:#?}");
        assert!(found.contains(&issue(4, "大方星", "大模型")), "{found:?}");
    }

    #[test]
    fn unusable_answers_give_no_issues() {
        let batch = [entry(1, 0, "text")];
        assert!(parse_issues("", &batch).is_empty());
        assert!(parse_issues("no errors", &batch).is_empty());
        assert!(parse_issues("{\"issues\":[]}", &batch).is_empty());
        assert!(parse_issues("} {", &batch).is_empty());
        assert!(parse_issues("{\"issues\": 3}", &batch).is_empty());
    }
}
