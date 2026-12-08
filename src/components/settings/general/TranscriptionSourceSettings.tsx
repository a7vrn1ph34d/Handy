import React from "react";
import { useTranslation } from "react-i18next";
import { SettingsGroup } from "../../ui/SettingsGroup";
import { SettingContainer } from "../../ui/SettingContainer";
import { Dropdown, type DropdownOption } from "../../ui/Dropdown";
import { ToggleSwitch } from "../../ui/ToggleSwitch";
import { ApiKeyField } from "../PostProcessingSettingsApi/ApiKeyField";
import { BaseUrlField } from "../PostProcessingSettingsApi/BaseUrlField";
import { useSettings } from "../../../hooks/useSettings";
import type { OnlineSttSettings, TranscriptionSource } from "@/bindings";

/** Providers whose API serves `/audio/transcriptions`; mirrors
 * `ONLINE_STT_PROVIDER_IDS` in settings.rs. Their base URL and API key are the
 * post-processing provider's, so a key is entered once for both features. */
const ONLINE_PROVIDER_IDS = ["groq", "openai", "custom"] as const;

/** Mirrors `default_online_stt_model` in settings.rs. */
const DEFAULT_MODELS: Record<string, string> = {
  groq: "whisper-large-v3-turbo",
  openai: "gpt-4o-mini-transcribe",
  custom: "whisper-1",
};

const DEFAULT_ONLINE_STT: Required<OnlineSttSettings> = {
  provider_id: "groq",
  model: DEFAULT_MODELS.groq,
  timeout_secs: 60,
  punctuate: true,
};

/** Model names suggested per provider; any other name can be typed. */
const MODEL_SUGGESTIONS: Record<string, string[]> = {
  groq: ["whisper-large-v3-turbo", "whisper-large-v3"],
  openai: ["gpt-4o-mini-transcribe", "gpt-4o-transcribe", "whisper-1"],
  custom: [],
};

/**
 * Picks where recordings are transcribed: the local model, or an online
 * OpenAI-compatible API such as Groq.
 */
export const TranscriptionSourceSettings: React.FC = () => {
  const { t } = useTranslation();
  const {
    settings,
    getSetting,
    updateSetting,
    isUpdating,
    updatePostProcessApiKey,
    updatePostProcessBaseUrl,
  } = useSettings();

  const source: TranscriptionSource =
    getSetting("transcription_source") ?? "local";
  const online: Required<OnlineSttSettings> = {
    ...DEFAULT_ONLINE_STT,
    ...(getSetting("online_stt") ?? {}),
  };
  const providerId = online.provider_id;
  const provider = settings?.post_process_providers?.find(
    (p) => p.id === providerId,
  );
  const apiKey = settings?.post_process_api_keys?.[providerId] ?? "";

  const patchOnline = (next: Partial<OnlineSttSettings>) =>
    updateSetting("online_stt", { ...online, ...next });

  const sourceOptions: DropdownOption[] = [
    { value: "local", label: t("settings.transcriptionSource.local") },
    { value: "online", label: t("settings.transcriptionSource.online") },
  ];

  const providerOptions: DropdownOption[] = ONLINE_PROVIDER_IDS.map((id) => ({
    value: id,
    label:
      id === "custom"
        ? t("settings.transcriptionSource.customProvider")
        : (settings?.post_process_providers?.find((p) => p.id === id)?.label ??
          id),
  }));

  const suggestions = MODEL_SUGGESTIONS[providerId] ?? [];
  const modelOptions: DropdownOption[] = [
    ...suggestions,
    ...(suggestions.includes(online.model) ? [] : [online.model]),
  ].map((model) => ({ value: model, label: model }));

  return (
    <SettingsGroup title={t("settings.transcriptionSource.title")}>
      <SettingContainer
        title={t("settings.transcriptionSource.source")}
        description={t("settings.transcriptionSource.sourceDescription")}
        descriptionMode="tooltip"
        grouped={true}
      >
        <Dropdown
          options={sourceOptions}
          selectedValue={source}
          onSelect={(value) =>
            updateSetting("transcription_source", value as TranscriptionSource)
          }
          disabled={isUpdating("transcription_source")}
        />
      </SettingContainer>

      {source === "online" && (
        <>
          <SettingContainer
            title={t("settings.transcriptionSource.provider")}
            description={t("settings.transcriptionSource.providerDescription")}
            descriptionMode="tooltip"
            grouped={true}
          >
            <Dropdown
              options={providerOptions}
              selectedValue={providerId}
              onSelect={(value) =>
                patchOnline({
                  provider_id: value,
                  model: DEFAULT_MODELS[value] ?? DEFAULT_MODELS.custom,
                })
              }
              disabled={isUpdating("online_stt")}
            />
          </SettingContainer>

          {providerId === "custom" && (
            <SettingContainer
              title={t("settings.transcriptionSource.baseUrl")}
              description={t("settings.transcriptionSource.baseUrlDescription")}
              descriptionMode="tooltip"
              grouped={true}
              layout="stacked"
            >
              <BaseUrlField
                value={provider?.base_url ?? ""}
                onBlur={(value) =>
                  void updatePostProcessBaseUrl("custom", value.trim())
                }
                disabled={isUpdating("post_process_base_url:custom")}
                placeholder="http://127.0.0.1:8000/v1"
              />
            </SettingContainer>
          )}

          <SettingContainer
            title={t("settings.transcriptionSource.model")}
            description={t("settings.transcriptionSource.modelDescription")}
            descriptionMode="tooltip"
            grouped={true}
          >
            {modelOptions.length > 1 ? (
              <Dropdown
                options={modelOptions}
                selectedValue={online.model}
                onSelect={(value) => patchOnline({ model: value })}
                disabled={isUpdating("online_stt")}
              />
            ) : (
              <BaseUrlField
                value={online.model}
                onBlur={(value) =>
                  patchOnline({
                    model: value.trim() || DEFAULT_MODELS[providerId],
                  })
                }
                disabled={isUpdating("online_stt")}
                placeholder={DEFAULT_MODELS[providerId]}
                className="min-w-[200px]"
              />
            )}
          </SettingContainer>

          <ToggleSwitch
            checked={online.punctuate ?? true}
            onChange={(enabled) => patchOnline({ punctuate: enabled })}
            isUpdating={isUpdating("online_stt")}
            label={t("settings.transcriptionSource.punctuate")}
            description={t("settings.transcriptionSource.punctuateDescription")}
            descriptionMode="tooltip"
            grouped={true}
          />

          <SettingContainer
            title={t("settings.transcriptionSource.apiKey")}
            description={t("settings.transcriptionSource.apiKeyDescription", {
              provider: provider?.label ?? providerId,
            })}
            descriptionMode="tooltip"
            grouped={true}
            layout="stacked"
          >
            <ApiKeyField
              value={apiKey}
              onBlur={(value) => {
                const trimmed = value.trim();
                if (trimmed !== apiKey) {
                  void updatePostProcessApiKey(providerId, trimmed);
                }
              }}
              disabled={isUpdating(`post_process_api_key:${providerId}`)}
              placeholder={
                providerId === "custom"
                  ? t("settings.transcriptionSource.apiKeyOptional")
                  : t("settings.transcriptionSource.apiKeyPlaceholder")
              }
            />
          </SettingContainer>

          <p className="px-4 pb-3 pt-1 text-xs text-mid-gray">
            {t("settings.transcriptionSource.privacyNote", {
              provider: provider?.label ?? providerId,
            })}
          </p>
        </>
      )}
    </SettingsGroup>
  );
};
