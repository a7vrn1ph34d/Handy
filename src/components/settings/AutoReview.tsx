import React from "react";
import { useTranslation } from "react-i18next";
import type { AutoReviewSettings } from "@/bindings";
import { useSettings } from "../../hooks/useSettings";
import { Dropdown, type DropdownOption } from "../ui/Dropdown";
import { SettingContainer } from "../ui/SettingContainer";
import { ToggleSwitch } from "../ui/ToggleSwitch";
import { BaseUrlField } from "./PostProcessingSettingsApi/BaseUrlField";

/** Mirrors `AutoReviewSettings::default` in settings.rs. */
const DEFAULT_AUTO_REVIEW: Required<AutoReviewSettings> = {
  enabled: false,
  provider_id: "groq",
  model: "qwen/qwen3.8-27b",
};

interface AutoReviewProps {
  descriptionMode?: "tooltip" | "inline";
  grouped?: boolean;
}

/**
 * Fork: an LLM reads recent dictations together and marks likely
 * misrecognitions in History, where the user accepts or dismisses them.
 */
export const AutoReview: React.FC<AutoReviewProps> = ({
  descriptionMode = "tooltip",
  grouped = true,
}) => {
  const { t } = useTranslation();
  const { settings, getSetting, updateSetting, isUpdating } = useSettings();
  const review: Required<AutoReviewSettings> = {
    ...DEFAULT_AUTO_REVIEW,
    ...(getSetting("auto_review") ?? {}),
  };
  const patch = (next: Partial<AutoReviewSettings>) =>
    updateSetting("auto_review", { ...review, ...next });
  const updating = isUpdating("auto_review");

  const providerOptions: DropdownOption[] = (
    settings?.post_process_providers ?? []
  )
    .filter((p) => p.id !== "apple_intelligence")
    .map((p) => ({ value: p.id, label: p.label }));

  return (
    <>
      <ToggleSwitch
        checked={review.enabled}
        onChange={(enabled) => patch({ enabled })}
        isUpdating={updating}
        label={t("settings.vocabulary.autoReview.label")}
        description={t("settings.vocabulary.autoReview.description")}
        descriptionMode={descriptionMode}
        grouped={grouped}
      />
      {review.enabled && (
        <>
          <SettingContainer
            title={t("settings.vocabulary.autoReview.provider")}
            description={t("settings.vocabulary.autoReview.description")}
            descriptionMode={descriptionMode}
            grouped={grouped}
          >
            <Dropdown
              options={providerOptions}
              selectedValue={review.provider_id}
              onSelect={(value) => patch({ provider_id: value })}
              disabled={updating}
            />
          </SettingContainer>
          <SettingContainer
            title={t("settings.vocabulary.autoReview.model")}
            description={t("settings.vocabulary.autoReview.description")}
            descriptionMode={descriptionMode}
            grouped={grouped}
          >
            <BaseUrlField
              value={review.model}
              onBlur={(value) =>
                patch({ model: value.trim() || DEFAULT_AUTO_REVIEW.model })
              }
              disabled={updating}
              placeholder={t("settings.vocabulary.autoReview.modelPlaceholder")}
              className="min-w-[200px]"
            />
          </SettingContainer>
        </>
      )}
    </>
  );
};
