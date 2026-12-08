//! Online speech-to-text: a finished recording is sent to an OpenAI-compatible
//! `/audio/transcriptions` endpoint (Groq, OpenAI, or a custom server) instead
//! of the local model, when `transcription_source` is `Online`.
//!
//! Adapted from cjpais/Handy PR #2508 (closed upstream, which keeps Handy
//! local-only). Unlike that PR, the endpoint's base URL and API key come from
//! the post-processing provider with the same id, so a key is entered once,
//! and requests share the post-processing HTTP client's connection pool.

use std::time::{Duration, Instant};

use log::{info, warn};
use reqwest::header::USER_AGENT;

use crate::language_detection::{LanguageDecision, LanguageSource};
use crate::managers::transcription::{finish_external_text, Transcription};
use crate::settings::{
    default_online_stt_model, AppSettings, TranscriptionSource, ONLINE_STT_PROVIDER_IDS,
};

/// Handy records 16 kHz mono.
const SAMPLE_RATE: u32 = 16_000;
/// Longest recording sent. 600 s of 16-bit 16 kHz audio is about 19 MB, under
/// the 25 MB upload limit of Groq's free tier and OpenAI.
const MAX_AUDIO_SECONDS: f64 = 600.0;
/// Largest response body read.
const MAX_RESPONSE_BYTES: u64 = 2 * 1024 * 1024;
/// Whisper reads at most 224 prompt tokens; stay well under that so a long
/// custom-word list can't make the request fail.
const MAX_PROMPT_CHARS: usize = 200;

/// Whether recordings go to the online backend.
pub fn is_enabled(settings: &AppSettings) -> bool {
    settings.transcription_source == TranscriptionSource::Online
}

/// Everything one request needs, resolved from settings.
#[derive(Debug, PartialEq)]
struct Endpoint {
    url: String,
    api_key: String,
    model: String,
    label: String,
}

/// Looks up the provider's base URL and API key in the post-processing
/// settings. Fails with a message meant for the user.
fn resolve_endpoint(settings: &AppSettings) -> Result<Endpoint, String> {
    let id = settings.online_stt.provider_id.as_str();
    if !ONLINE_STT_PROVIDER_IDS.contains(&id) {
        return Err(format!(
            "Online transcription provider '{id}' is not supported"
        ));
    }
    let provider = settings
        .post_process_providers
        .iter()
        .find(|provider| provider.id == id)
        .ok_or_else(|| format!("Provider '{id}' is missing from settings"))?;
    let api_key = settings
        .post_process_api_keys
        .get(id)
        .map(|key| key.trim().to_string())
        .unwrap_or_default();
    // A custom server may run without authentication; the hosted ones can't.
    if api_key.is_empty() && id != "custom" {
        return Err(format!("No {} API key is set", provider.label));
    }
    let model = match settings.online_stt.model.trim() {
        "" => default_online_stt_model(id),
        model => model.to_string(),
    };
    Ok(Endpoint {
        url: transcriptions_url(&validate_url(&provider.base_url)?),
        api_key,
        model,
        label: provider.label.clone(),
    })
}

/// Only http/https with a host is a usable endpoint.
fn validate_url(base_url: &str) -> Result<String, String> {
    let parsed = reqwest::Url::parse(base_url.trim())
        .map_err(|e| format!("Endpoint URL is not valid: {e}"))?;
    match parsed.scheme() {
        "http" | "https" => {}
        other => return Err(format!("Endpoint URL must be http or https, got {other}")),
    }
    if parsed.host_str().unwrap_or("").is_empty() {
        return Err("Endpoint URL has no host".to_string());
    }
    Ok(parsed.to_string())
}

/// Accepts `https://host/v1` or the full endpoint; adds
/// `/audio/transcriptions` only when it is not already there.
fn transcriptions_url(base_url: &str) -> String {
    let base = base_url.trim().trim_end_matches('/');
    if base.ends_with("/audio/transcriptions") {
        base.to_string()
    } else {
        format!("{base}/audio/transcriptions")
    }
}

/// The ISO-639-1 code to pin the request to: the language picked in settings,
/// else the only language the person speaks. `None` lets the endpoint detect
/// it, which Whisper does well enough for mixed-language speakers.
fn language_hint(settings: &AppSettings) -> Option<String> {
    let selected = settings.selected_language.trim();
    let pick = if !selected.is_empty() && !selected.eq_ignore_ascii_case("auto") {
        selected
    } else if let [only] = settings.spoken_languages.as_slice() {
        only.as_str()
    } else {
        return None;
    };
    // `pt-BR` -> `pt`, `zh-Hans` -> `zh`: the endpoints take the base code.
    let base = pick.split(['-', '_']).next()?.to_ascii_lowercase();
    let valid = (2..=3).contains(&base.len()) && base.chars().all(|c| c.is_ascii_lowercase());
    valid.then_some(base)
}

/// Whisper copies the style of its prompt. Without a punctuated example it
/// often writes Chinese with no punctuation at all, and a bare list of custom
/// words strips punctuation from English too. Tested on Groq
/// whisper-large-v3-turbo, 2026-12-01.
const ZH_PUNCTUATION_EXAMPLE: &str = "以下是普通话的句子，使用标点符号。";
const EN_PUNCTUATION_EXAMPLE: &str = "Hello, welcome. This sentence has punctuation.";

/// A punctuated sentence in a language the person speaks: the one picked in
/// settings, else their spoken languages. Chinese wins when present, since the
/// Chinese example also keeps English punctuated. Other languages get none:
/// an example in the wrong language can pull the output toward it.
fn punctuation_example(settings: &AppSettings) -> Option<&'static str> {
    let selected = settings.selected_language.trim();
    let languages: Vec<&str> = if !selected.is_empty() && !selected.eq_ignore_ascii_case("auto") {
        vec![selected]
    } else {
        settings
            .spoken_languages
            .iter()
            .map(|l| l.as_str())
            .collect()
    };
    let base = |l: &str| {
        l.split(['-', '_'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
    };
    if languages.iter().any(|l| base(l) == "zh") {
        Some(ZH_PUNCTUATION_EXAMPLE)
    } else if languages.iter().any(|l| base(l) == "en") {
        Some(EN_PUNCTUATION_EXAMPLE)
    } else {
        None
    }
}

/// The Whisper prompt: a punctuation example, then the custom words, which
/// bias the spelling of names and jargon. Words are cut at a word boundary to
/// stay under the prompt limit.
fn whisper_prompt(settings: &AppSettings) -> Option<String> {
    let mut prompt = punctuation_example(settings)
        .unwrap_or_default()
        .to_string();
    let mut first_word = true;
    for word in settings
        .custom_words
        .iter()
        .map(|w| w.trim())
        .filter(|w| !w.is_empty())
    {
        // "。会话" reads naturally; after an English sentence a space is needed.
        let separator = match (first_word, prompt.chars().last()) {
            (false, _) => ", ",
            (true, Some(c)) if c.is_ascii() => " ",
            (true, _) => "",
        };
        if prompt.chars().count() + separator.len() + word.chars().count() > MAX_PROMPT_CHARS {
            break;
        }
        prompt.push_str(separator);
        prompt.push_str(word);
        first_word = false;
    }
    (!prompt.is_empty()).then_some(prompt)
}

/// 16 kHz mono f32 samples -> 16-bit PCM WAV, in memory.
fn wav_bytes(pcm: &[f32], sample_rate: u32) -> Vec<u8> {
    let data_len = (pcm.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 2).to_le_bytes()); // byte rate
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for sample in pcm {
        let value = (sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}

/// `{"text": "..."}` is the documented shape; plain text is accepted too,
/// because some local servers answer with the transcript alone.
fn parse_transcript(body: &str) -> String {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|value| {
            value
                .get("text")
                .and_then(|text| text.as_str())
                .map(|text| text.to_string())
        })
        .unwrap_or_else(|| body.trim().to_string())
}

/// Whisper often writes ASCII punctuation inside Chinese text ("开会,讨论").
/// Turns `, ? ! : ;` into their full-width forms when the nearest non-space
/// character on either side is a Han character, and `.` into `。` only after
/// one (so "Mr.王" and "..." stay as they are). Spaces around a converted
/// mark are dropped. Numbers and English sentences are left alone.
fn fullwidth_cjk_punctuation(text: &str) -> String {
    use crate::chinese_script::is_han;

    let chars: Vec<char> = text.chars().collect();
    let neighbour = |from: usize, step: isize| -> Option<char> {
        let mut i = from as isize + step;
        while i >= 0 && (i as usize) < chars.len() {
            let c = chars[i as usize];
            if !c.is_whitespace() {
                return Some(c);
            }
            i += step;
        }
        None
    };

    let mut out = String::with_capacity(text.len());
    let mut skip_spaces = false;
    for (i, &c) in chars.iter().enumerate() {
        if skip_spaces && c.is_whitespace() {
            continue;
        }
        skip_spaces = false;
        let prev = neighbour(i, -1);
        let next = neighbour(i, 1);
        let prev_han = prev.is_some_and(is_han);
        let next_han = next.is_some_and(is_han);
        let wide = match c {
            ',' | '?' | '!' | ':' | ';' if prev_han || next_han => Some(match c {
                ',' => '，',
                '?' => '？',
                '!' => '！',
                ':' => '：',
                _ => '；',
            }),
            '.' if prev_han && chars.get(i + 1) != Some(&'.') => Some('。'),
            _ => None,
        };
        match wide {
            Some(w) => {
                out.truncate(out.trim_end().len());
                out.push(w);
                skip_spaces = true;
            }
            None => out.push(c),
        }
    }
    out
}

/// Sends a finished 16 kHz recording to the configured endpoint and returns
/// its text, cleaned up the same way a local transcript is.
pub async fn transcribe(settings: &AppSettings, pcm: &[f32]) -> Result<Transcription, String> {
    if pcm.is_empty() {
        return Err("No audio to transcribe".to_string());
    }
    let seconds = pcm.len() as f64 / SAMPLE_RATE as f64;
    if seconds > MAX_AUDIO_SECONDS {
        return Err(format!(
            "Recording is {seconds:.0} s long; online transcription takes at most {MAX_AUDIO_SECONDS:.0} s"
        ));
    }

    let endpoint = resolve_endpoint(settings)?;
    let language = language_hint(settings);
    let wav = wav_bytes(pcm, SAMPLE_RATE);
    info!(
        "online_stt: sending {:.2} s of audio ({} bytes) to {} (model: {}, language: {})",
        seconds,
        wav.len(),
        endpoint.url,
        endpoint.model,
        language.as_deref().unwrap_or("auto")
    );

    let file = reqwest::multipart::Part::bytes(wav)
        .file_name("audio.wav")
        .mime_str("audio/wav")
        .map_err(|e| format!("Could not build the audio part: {e}"))?;
    let mut form = reqwest::multipart::Form::new()
        .part("file", file)
        .text("model", endpoint.model.clone())
        .text("response_format", "json")
        .text("temperature", "0");
    if let Some(language) = &language {
        form = form.text("language", language.clone());
    }
    if let Some(prompt) = whisper_prompt(settings) {
        form = form.text("prompt", prompt);
    }

    let client = crate::llm_client::shared_client(&endpoint.url)?;
    let timeout = Duration::from_secs(settings.online_stt.timeout_secs.clamp(5, 600));
    let mut request = client
        .post(&endpoint.url)
        .header(USER_AGENT, "Handy/1.0 (+https://github.com/cjpais/Handy)")
        .timeout(timeout)
        .multipart(form);
    if !endpoint.api_key.is_empty() {
        request = request.bearer_auth(&endpoint.api_key);
    }

    let started = Instant::now();
    let response = request.send().await.map_err(|e| {
        let message = if e.is_timeout() {
            format!(
                "{} did not answer within {} s",
                endpoint.label,
                timeout.as_secs()
            )
        } else if e.is_connect() {
            format!("Could not connect to {}: {e}", endpoint.label)
        } else {
            format!("Request to {} failed: {e}", endpoint.label)
        };
        warn!("online_stt: {message}");
        message
    })?;
    let status = response.status();
    let elapsed_ms = started.elapsed().as_millis();
    if response
        .content_length()
        .is_some_and(|length| length > MAX_RESPONSE_BYTES)
    {
        return Err(format!("{} sent an oversized response", endpoint.label));
    }
    let body = response
        .text()
        .await
        .map_err(|e| format!("Could not read the response from {}: {e}", endpoint.label))?;

    if !status.is_success() {
        let snippet: String = body.chars().take(300).collect();
        warn!(
            "online_stt: {} returned {status} in {elapsed_ms} ms: {snippet}",
            endpoint.url
        );
        return Err(format!("{} returned {status}: {snippet}", endpoint.label));
    }

    let raw = parse_transcript(&body);
    info!(
        "online_stt: {} answered in {elapsed_ms} ms, {} chars",
        endpoint.label,
        raw.chars().count()
    );
    let raw_text = raw.clone();
    let mut text = finish_external_text(raw, settings, language.as_deref());
    // Fork: Whisper sometimes drops all punctuation; see punctuate.rs.
    let mut punctuated = false;
    if settings.online_stt.punctuate && crate::punctuate::needs_punctuation(&text) {
        if let Some(fixed) = crate::punctuate::punctuate(settings, &text).await {
            text = fixed;
            punctuated = true;
        }
    }
    let text = fullwidth_cjk_punctuation(&text);
    Ok(Transcription {
        text,
        language: Some(LanguageDecision {
            source: if language.is_some() {
                LanguageSource::Selected
            } else {
                LanguageSource::Model
            },
            language,
        }),
        raw_text: Some(raw_text),
        punctuated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::get_default_settings;

    fn online_settings(provider_id: &str, api_key: &str) -> AppSettings {
        let mut settings = get_default_settings();
        settings.transcription_source = TranscriptionSource::Online;
        settings.online_stt.provider_id = provider_id.to_string();
        settings.online_stt.model = default_online_stt_model(provider_id);
        settings
            .post_process_api_keys
            .insert(provider_id.to_string(), api_key.to_string());
        settings
    }

    #[test]
    fn wav_header_is_well_formed() {
        let wav = wav_bytes(&[0.0, 0.5, -0.5], 16_000);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(wav.len(), 44 + 3 * 2);
        let declared = u32::from_le_bytes([wav[40], wav[41], wav[42], wav[43]]);
        assert_eq!(declared, 6);
    }

    #[test]
    fn widens_punctuation_inside_chinese() {
        let cases = [
            (
                "今天下午三点开会,讨论Handy的在线转写功能。",
                "今天下午三点开会，讨论Handy的在线转写功能。",
            ),
            ("你吃饭了吗?", "你吃饭了吗？"),
            ("太好了! 我们走吧.", "太好了！我们走吧。"),
            ("注意:明天放假;后天上班", "注意：明天放假；后天上班"),
            ("我用Handy, 很好用", "我用Handy，很好用"),
            ("开会 , 讨论", "开会，讨论"),
        ];
        for (input, expected) in cases {
            assert_eq!(fullwidth_cjk_punctuation(input), expected, "{input}");
        }
    }

    #[test]
    fn leaves_english_and_numbers_alone() {
        for input in [
            "Hello, world! How are you?",
            "价格是3,000元",
            "12:30开会",
            "版本1.5发布",
            "Mr.王来了",
            "等等...",
            "用Node.js写",
            "见 https://example.com:8080/a",
            "",
        ] {
            assert_eq!(fullwidth_cjk_punctuation(input), input, "{input}");
        }
    }

    #[test]
    fn parses_json_and_plain_text() {
        assert_eq!(parse_transcript(r#"{"text":"hello"}"#), "hello");
        assert_eq!(parse_transcript("  plain text\n"), "plain text");
    }

    #[test]
    fn url_handling() {
        assert!(validate_url("ftp://host/x").is_err());
        assert!(validate_url("not-a-url").is_err());
        assert_eq!(
            transcriptions_url("https://api.groq.com/openai/v1"),
            "https://api.groq.com/openai/v1/audio/transcriptions"
        );
        assert_eq!(
            transcriptions_url("http://127.0.0.1:8080/v1/audio/transcriptions/"),
            "http://127.0.0.1:8080/v1/audio/transcriptions"
        );
    }

    #[test]
    fn groq_endpoint_comes_from_the_post_processing_provider() {
        let endpoint = resolve_endpoint(&online_settings("groq", " gsk_test ")).unwrap();
        assert_eq!(
            endpoint.url,
            "https://api.groq.com/openai/v1/audio/transcriptions"
        );
        assert_eq!(endpoint.api_key, "gsk_test");
        assert_eq!(endpoint.model, "whisper-large-v3-turbo");
    }

    #[test]
    fn hosted_provider_needs_a_key_custom_does_not() {
        assert!(resolve_endpoint(&online_settings("groq", "")).is_err());
        assert!(resolve_endpoint(&online_settings("custom", "")).is_ok());
        assert!(resolve_endpoint(&online_settings("anthropic", "k")).is_err());
    }

    #[test]
    fn language_hint_uses_selection_then_single_spoken_language() {
        let mut settings = get_default_settings();
        assert_eq!(language_hint(&settings), None);
        settings.spoken_languages = vec!["zh-Hans".into()];
        assert_eq!(language_hint(&settings).as_deref(), Some("zh"));
        settings.spoken_languages = vec!["zh".into(), "en".into()];
        assert_eq!(language_hint(&settings), None);
        settings.selected_language = "pt-BR".into();
        assert_eq!(language_hint(&settings).as_deref(), Some("pt"));
    }

    #[test]
    fn prompt_is_capped_at_a_word_boundary() {
        let mut settings = get_default_settings();
        settings.spoken_languages = vec!["en".into()];
        settings.custom_words = (0..100).map(|i| format!("word{i}")).collect();
        let prompt = whisper_prompt(&settings).unwrap();
        assert!(prompt.chars().count() <= MAX_PROMPT_CHARS);
        assert!(prompt.starts_with(EN_PUNCTUATION_EXAMPLE));
        assert!(prompt.ends_with(|c: char| c.is_ascii_digit()));
    }

    #[test]
    fn prompt_carries_a_punctuation_example_in_the_right_language() {
        let mut settings = get_default_settings();
        settings.selected_language = "auto".into();
        settings.custom_words = vec![" ".into(), "会话".into()];

        settings.spoken_languages = vec!["en".into(), "zh".into()];
        assert_eq!(
            whisper_prompt(&settings).as_deref(),
            Some("以下是普通话的句子，使用标点符号。会话")
        );

        settings.spoken_languages = vec!["en".into()];
        assert_eq!(
            whisper_prompt(&settings).as_deref(),
            Some("Hello, welcome. This sentence has punctuation. 会话")
        );

        // An explicit selection overrides the spoken languages.
        settings.selected_language = "zh-Hans".into();
        assert!(whisper_prompt(&settings)
            .unwrap()
            .starts_with(ZH_PUNCTUATION_EXAMPLE));

        // No example for other languages; custom words alone, or nothing.
        settings.selected_language = "fr".into();
        assert_eq!(whisper_prompt(&settings).as_deref(), Some("会话"));
        settings.custom_words.clear();
        assert_eq!(whisper_prompt(&settings), None);
    }

    /// End-to-end through the real HTTP client against a local socket that
    /// plays the endpoint: catches multipart, auth header and parsing.
    #[test]
    fn posts_wav_and_reads_the_transcript() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut request = Vec::new();
            let mut chunk = [0u8; 8192];
            let header_end = loop {
                let read = stream.read(&mut chunk).expect("read");
                assert!(read > 0, "connection closed before headers");
                request.extend_from_slice(&chunk[..read]);
                if let Some(pos) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos;
                }
            };
            let head = String::from_utf8_lossy(&request[..header_end]).to_string();
            let length = head
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().ok())
                        .flatten()
                })
                .unwrap_or(0);
            while request.len() < header_end + 4 + length {
                let read = stream.read(&mut chunk).expect("read body");
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&chunk[..read]);
            }
            let text = String::from_utf8_lossy(&request).to_string();
            let body = r#"{"text":"  ok  "}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(response.as_bytes()).expect("write");
            text
        });

        let mut settings = online_settings("custom", "secret");
        if let Some(provider) = settings
            .post_process_providers
            .iter_mut()
            .find(|p| p.id == "custom")
        {
            provider.base_url = format!("http://{addr}/v1");
        }
        settings.custom_words = vec!["Handy".into()];
        let pcm = vec![0.1f32; 16_000];
        let result = tauri::async_runtime::block_on(transcribe(&settings, &pcm));
        let request = server.join().expect("server");
        assert!(request.starts_with("POST /v1/audio/transcriptions"));
        assert!(
            request.contains("RIFF"),
            "the request must carry a WAV body"
        );
        assert!(
            request.contains("whisper-1"),
            "the request must name the model"
        );
        assert!(request.contains("Bearer secret"));
        assert!(request.contains("Handy"), "custom words go in the prompt");
        assert_eq!(result.expect("transcribe").text, "ok");
    }

    /// Real request to Groq. Run by hand:
    /// `GROQ_API_KEY=... HANDY_TEST_WAV=/path/16k-mono.wav cargo test --lib online_stt::tests::groq_live -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn groq_live() {
        // HANDY_TEST_WAV: one or more 16 kHz mono WAVs, separated by ':'.
        // Settings match a mixed Chinese/English speaker with one custom word.
        let key = std::env::var("GROQ_API_KEY").expect("GROQ_API_KEY");
        let paths = std::env::var("HANDY_TEST_WAV").expect("HANDY_TEST_WAV");
        let mut settings = online_settings("groq", &key);
        settings.selected_language = "auto".into();
        settings.spoken_languages = vec!["en".into(), "zh".into()];
        settings.custom_words = vec!["Handy".into()];
        for path in paths.split(':') {
            let mut reader = hound::WavReader::open(path).expect("open wav");
            let spec = reader.spec();
            assert_eq!(
                (spec.sample_rate, spec.channels),
                (16_000, 1),
                "need 16 kHz mono"
            );
            let pcm: Vec<f32> = reader
                .samples::<i16>()
                .map(|s| s.expect("sample") as f32 / i16::MAX as f32)
                .collect();
            let started = Instant::now();
            let result = tauri::async_runtime::block_on(transcribe(&settings, &pcm)).expect("groq");
            println!("{:?} -> {:?}", started.elapsed(), result.text);
            assert!(!result.text.trim().is_empty());
        }
    }
}
