import React from "react";
import { useTranslation } from "react-i18next";
import { Dropdown } from "../ui/Dropdown";
import { Input } from "../ui/Input";
import { SettingContainer } from "../ui/SettingContainer";
import { useSettings } from "../../hooks/useSettings";
import { RecordingRetentionPeriod } from "@/bindings";

interface RecordingRetentionPeriodProps {
  descriptionMode?: "inline" | "tooltip";
  grouped?: boolean;
}

export const RecordingRetentionPeriodSelector: React.FC<RecordingRetentionPeriodProps> =
  React.memo(({ descriptionMode = "tooltip", grouped = false }) => {
    const { t } = useTranslation();
    const { getSetting, updateSetting, isUpdating } = useSettings();

    const selectedRetentionPeriod =
      getSetting("recording_retention_period") || "never";
    const historyLimit = getSetting("history_limit") || 5;
    const sizeLimitGb = getSetting("recording_size_limit_gb") || 10;

    const handleSizeLimitChange = (
      event: React.ChangeEvent<HTMLInputElement>,
    ) => {
      const value = parseInt(event.target.value, 10);
      if (!isNaN(value) && value >= 1) {
        updateSetting("recording_size_limit_gb", value);
      }
    };

    const handleRetentionPeriodSelect = async (period: string) => {
      await updateSetting(
        "recording_retention_period",
        period as RecordingRetentionPeriod,
      );
    };

    const retentionOptions = [
      { value: "never", label: t("settings.debug.recordingRetention.never") },
      {
        value: "preserve_limit",
        label: t("settings.debug.recordingRetention.preserveLimit", {
          count: Number(historyLimit),
        }),
      },
      { value: "days3", label: t("settings.debug.recordingRetention.days3") },
      { value: "weeks2", label: t("settings.debug.recordingRetention.weeks2") },
      {
        value: "months3",
        label: t("settings.debug.recordingRetention.months3"),
      },
      {
        value: "size_limit",
        label: t("settings.debug.recordingRetention.sizeLimit", {
          size: Number(sizeLimitGb),
        }),
      },
    ];

    return (
      <>
        <SettingContainer
          title={t("settings.debug.recordingRetention.title")}
          description={t("settings.debug.recordingRetention.description")}
          descriptionMode={descriptionMode}
          grouped={grouped}
        >
          <Dropdown
            options={retentionOptions}
            selectedValue={selectedRetentionPeriod}
            onSelect={handleRetentionPeriodSelect}
            placeholder={t("settings.debug.recordingRetention.placeholder")}
            disabled={isUpdating("recording_retention_period")}
          />
        </SettingContainer>
        {selectedRetentionPeriod === "size_limit" && (
          <SettingContainer
            title={t("settings.debug.recordingRetention.sizeLimitTitle")}
            description={t(
              "settings.debug.recordingRetention.sizeLimitDescription",
            )}
            descriptionMode={descriptionMode}
            grouped={grouped}
            layout="horizontal"
          >
            <div className="flex items-center space-x-2">
              <Input
                type="number"
                min="1"
                max="10000"
                value={sizeLimitGb}
                onChange={handleSizeLimitChange}
                disabled={isUpdating("recording_size_limit_gb")}
                className="w-20"
              />
              <span className="text-sm text-text">GB</span>
            </div>
          </SettingContainer>
        )}
      </>
    );
  });

RecordingRetentionPeriodSelector.displayName =
  "RecordingRetentionPeriodSelector";
