//! Fork: puts punctuation back into online transcripts that come without it.
//!
//! Whisper takes its punctuation from the prompt's example sentence, but not
//! reliably: Chinese mixed with English words often comes back as one
//! unbroken run. Other models and prompts did no better (re-sent recordings,
//! experiments/punct-20261208 in the project). So when a Chinese transcript
//! has (almost) no punctuation, an LLM adds it. The answer is used only if
//! it kept every word and character, so this can't change what was said; on
//! any failure, or after a short timeout, the transcript stays as it came.
//! It uses the LLM configured for automatic review (default Groq
//! `qwen/qwen3.8-27b`, about 0.1-0.2 s).

use crate::settings::AppSettings;
use log::{debug, info};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(3);

/// Fewer Han characters than this is too short to need it.
const MIN_HAN: usize = 8;

/// At least one mark per this many Han characters counts as punctuated.
const HAN_PER_MARK: usize = 20;

const SYSTEM_PROMPT: &str = "Add punctuation to this speech-to-text transcript. \
Mandarin with some English words. Use full-width Chinese punctuation (，。？！、). \
Do not change, add, remove or reorder any word or character; only insert punctuation. \
Reply with the punctuated text only.";

fn is_han(c: char) -> bool {
    matches!(c, '\u{4E00}'..='\u{9FFF}' | '\u{3400}'..='\u{4DBF}')
}

fn is_kana(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30FF}')
}

fn is_mark(c: char) -> bool {
    "，。？！、；：,.?!;:".contains(c)
}

/// Chinese text with no punctuation, or far too little for its length.
/// Japanese (any kana) is left alone; the prompt is for Mandarin.
pub fn needs_punctuation(text: &str) -> bool {
    if text.chars().any(is_kana) {
        return false;
    }
    let han = text.chars().filter(|&c| is_han(c)).count();
    let marks = text.chars().filter(|&c| is_mark(c)).count();
    han >= MIN_HAN && marks * HAN_PER_MARK < han
}

/// The same words and characters in the same order; punctuation and spacing
/// may differ.
fn same_words(a: &str, b: &str) -> bool {
    let words = |s: &str| {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
    };
    words(a) == words(b)
}

/// `text` with punctuation added, or `None` to keep it as it is.
pub async fn punctuate(settings: &AppSettings, text: &str) -> Option<String> {
    let config = &settings.auto_review;
    let provider = settings
        .post_process_providers
        .iter()
        .find(|p| p.id == config.provider_id)?;
    let api_key = settings
        .post_process_api_keys
        .get(&config.provider_id)
        .map(|k| k.trim().to_string())
        .unwrap_or_default();
    if (api_key.is_empty() && provider.id != "custom") || config.model.trim().is_empty() {
        debug!("punctuate: no LLM configured, keeping the transcript");
        return None;
    }

    let started = Instant::now();
    let request = crate::llm_client::send_chat_completion_with_schema(
        provider,
        api_key,
        config.model.trim(),
        text.to_string(),
        Some(SYSTEM_PROMPT.to_string()),
        None,
        true,
    );
    let answer = match tokio::time::timeout(TIMEOUT, request).await {
        Ok(Ok(Some(answer))) => answer.trim().to_string(),
        Ok(Ok(None)) => return None,
        Ok(Err(err)) => {
            info!(
                "punctuate: request failed after {:?}: {err}",
                started.elapsed()
            );
            return None;
        }
        Err(_) => {
            info!("punctuate: no answer within {TIMEOUT:?}, keeping the transcript");
            return None;
        }
    };
    if answer.is_empty() || !same_words(text, &answer) {
        info!(
            "punctuate: answer changed the words, keeping the transcript ({:?})",
            started.elapsed()
        );
        return None;
    }
    info!(
        "punctuate: added punctuation in {:?} ({} -> {} chars)",
        started.elapsed(),
        text.chars().count(),
        answer.chars().count()
    );
    Some(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_chinese_without_punctuation() {
        // Real Whisper outputs from 2026-12-08.
        assert!(needs_punctuation(
            "看一下我们现在这个online我选了online之后他应该是可以选模型还是什么或者选供应商啊怎么的我现在只能点online"
        ));
        assert!(needs_punctuation("你看通知那边是正常的做法吗还是怎么样"));
        assert!(!needs_punctuation("然后怎么没有这个 嗯 标点了？"));
        assert!(!needs_punctuation("你自己搞呗。不用我来搞了吧。"));
        assert!(!needs_punctuation("好的"));
        assert!(!needs_punctuation(
            "This sentence has no punctuation at all here"
        ));
        assert!(!needs_punctuation(
            "これは日本語の文章です句読点がありません"
        ));
    }

    #[test]
    fn only_punctuation_and_spacing_may_change() {
        let raw = "然后怎么没有这个 嗯 标点了";
        assert!(same_words(raw, "然后怎么没有这个，嗯，标点了？"));
        assert!(!same_words(raw, "然后怎么没有这个标点了？"));
        assert!(!same_words(raw, "然后为什么没有这个，嗯，标点了？"));
        assert!(same_words("选了online之后", "选了 online 之后，"));
    }
}
