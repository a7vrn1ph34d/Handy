use crate::managers::{
    history::{HistoryEntry, HistoryManager, PaginatedHistory},
    transcription_jobs::TranscriptionJobManager,
};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{AppHandle, State};

#[tauri::command]
#[specta::specta]
pub async fn get_history_entries(
    _app: AppHandle,
    history_manager: State<'_, Arc<HistoryManager>>,
    cursor: Option<i64>,
    limit: Option<usize>,
) -> Result<PaginatedHistory, String> {
    history_manager
        .get_history_entries(cursor, limit)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn toggle_history_entry_saved(
    _app: AppHandle,
    history_manager: State<'_, Arc<HistoryManager>>,
    id: i64,
) -> Result<(), String> {
    history_manager
        .toggle_saved_status(id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn get_audio_file_path(
    _app: AppHandle,
    history_manager: State<'_, Arc<HistoryManager>>,
    file_name: String,
) -> Result<String, String> {
    let path = history_manager.get_audio_file_path(&file_name);
    path.to_str()
        .ok_or_else(|| "Invalid file path".to_string())
        .map(|s| s.to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn delete_history_entry(
    _app: AppHandle,
    history_manager: State<'_, Arc<HistoryManager>>,
    jobs: State<'_, Arc<TranscriptionJobManager>>,
    id: i64,
) -> Result<(), String> {
    jobs.cancel(id);
    history_manager
        .delete_entry(id)
        .await
        .map_err(|e| e.to_string())
}

/// Queues the entry to be transcribed again with the current model. Its
/// progress and outcome arrive as `TranscriptionJob` events.
#[tauri::command]
#[specta::specta]
pub fn retry_history_entry_transcription(jobs: State<'_, Arc<TranscriptionJobManager>>, id: i64) {
    jobs.retry(id);
}

/// Stops the entry's background transcription: a queued one is dropped, a
/// running one stops after the chunk it is on. The entry keeps the text it
/// had before.
#[tauri::command]
#[specta::specta]
pub fn cancel_history_entry_transcription(jobs: State<'_, Arc<TranscriptionJobManager>>, id: i64) {
    jobs.cancel(id);
}

/// Adds an audio or video file to History and queues its transcription.
/// Fails without adding anything if the file has no audio Handy can read.
#[tauri::command]
#[specta::specta]
pub async fn transcribe_file(
    jobs: State<'_, Arc<TranscriptionJobManager>>,
    path: String,
) -> Result<HistoryEntry, String> {
    let jobs = Arc::clone(&jobs);
    tauri::async_runtime::spawn_blocking(move || jobs.transcribe_file(PathBuf::from(path)))
        .await
        .map_err(|e| format!("Failed to read the file: {}", e))?
        .map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn update_history_limit(
    app: AppHandle,
    history_manager: State<'_, Arc<HistoryManager>>,
    limit: usize,
) -> Result<(), String> {
    let mut settings = crate::settings::get_settings(&app);
    settings.history_limit = limit;
    crate::settings::write_settings(&app, settings);

    history_manager
        .cleanup_old_entries()
        .map_err(|e| e.to_string())?;

    Ok(())
}

/// Fork: saves the user's correction of a history entry (what was really
/// said); an empty or unchanged text clears it.
#[tauri::command]
#[specta::specta]
pub async fn save_history_correction(
    history_manager: State<'_, Arc<HistoryManager>>,
    id: i64,
    text: String,
) -> Result<HistoryEntry, String> {
    history_manager
        .save_correction(id, &text)
        .map_err(|e| e.to_string())
}

/// Fork: misrecognitions learned from corrections, most frequent first.
#[tauri::command]
#[specta::specta]
pub async fn get_correction_suggestions(
    history_manager: State<'_, Arc<HistoryManager>>,
) -> Result<Vec<crate::corrections::CorrectionSuggestion>, String> {
    history_manager
        .correction_suggestions()
        .map_err(|e| e.to_string())
}

/// Fork: marks a suggestion as handled ("rule", "word" or "dismissed").
#[tauri::command]
#[specta::specta]
pub async fn decide_correction_suggestion(
    history_manager: State<'_, Arc<HistoryManager>>,
    wrong: String,
    right: String,
    decision: String,
) -> Result<(), String> {
    if !matches!(decision.as_str(), "rule" | "word" | "dismissed") {
        return Err(format!("Invalid decision: {decision}"));
    }
    history_manager
        .decide_correction(&wrong, &right, &decision)
        .map_err(|e| e.to_string())
}

/// Fork: replaces the list of replacement rules.
#[tauri::command]
#[specta::specta]
pub async fn update_replacement_rules(
    app: AppHandle,
    rules: Vec<crate::corrections::ReplacementRule>,
) -> Result<(), String> {
    let mut settings = crate::settings::get_settings(&app);
    settings.replacement_rules = rules
        .into_iter()
        .filter(|r| !r.from.trim().is_empty())
        .collect();
    crate::settings::write_settings(&app, settings);
    Ok(())
}

/// Fork: total size, in GB, of recordings kept under the size limit.
#[tauri::command]
#[specta::specta]
pub async fn update_recording_size_limit(
    app: AppHandle,
    history_manager: State<'_, Arc<HistoryManager>>,
    gb: u32,
) -> Result<(), String> {
    if gb == 0 {
        return Err("The size limit must be at least 1 GB".to_string());
    }
    let mut settings = crate::settings::get_settings(&app);
    settings.recording_size_limit_gb = gb;
    crate::settings::write_settings(&app, settings);

    history_manager
        .cleanup_old_entries()
        .map_err(|e| e.to_string())?;

    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn update_recording_retention_period(
    app: AppHandle,
    history_manager: State<'_, Arc<HistoryManager>>,
    period: String,
) -> Result<(), String> {
    use crate::settings::RecordingRetentionPeriod;

    let retention_period = match period.as_str() {
        "never" => RecordingRetentionPeriod::Never,
        "preserve_limit" => RecordingRetentionPeriod::PreserveLimit,
        "days3" => RecordingRetentionPeriod::Days3,
        "weeks2" => RecordingRetentionPeriod::Weeks2,
        "months3" => RecordingRetentionPeriod::Months3,
        "size_limit" => RecordingRetentionPeriod::SizeLimit,
        _ => return Err(format!("Invalid retention period: {}", period)),
    };

    let mut settings = crate::settings::get_settings(&app);
    settings.recording_retention_period = retention_period;
    crate::settings::write_settings(&app, settings);

    history_manager
        .cleanup_old_entries()
        .map_err(|e| e.to_string())?;

    Ok(())
}

/// Fork: likely misrecognitions found by the automatic review, waiting for
/// the user.
#[tauri::command]
#[specta::specta]
pub async fn get_review_issues(
    history_manager: State<'_, Arc<HistoryManager>>,
) -> Result<Vec<crate::review::ReviewIssue>, String> {
    history_manager.review_issues().map_err(|e| e.to_string())
}

/// Fork: accepts (corrects the entry) or dismisses a review issue.
#[tauri::command]
#[specta::specta]
pub async fn resolve_review_issue(
    history_manager: State<'_, Arc<HistoryManager>>,
    issue: crate::review::ReviewIssue,
    accept: bool,
) -> Result<(), String> {
    history_manager
        .resolve_review_issue(&issue, accept)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Fork: reviews the last `count` dictations not reviewed yet; returns how
/// many new issues were found.
#[tauri::command]
#[specta::specta]
pub async fn review_history(app: AppHandle, count: u32) -> Result<u32, String> {
    crate::review::review_history(&app, count as usize)
        .await
        .map(|n| n as u32)
}

/// Fork: settings of the automatic review.
#[tauri::command]
#[specta::specta]
pub async fn change_auto_review_setting(
    app: AppHandle,
    value: crate::settings::AutoReviewSettings,
) -> Result<(), String> {
    let mut settings = crate::settings::get_settings(&app);
    settings.auto_review = crate::settings::AutoReviewSettings {
        enabled: value.enabled,
        provider_id: value.provider_id.trim().to_string(),
        model: value.model.trim().to_string(),
    };
    crate::settings::write_settings(&app, settings);
    Ok(())
}
