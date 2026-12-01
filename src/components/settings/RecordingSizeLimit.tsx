import React from "react";
import { useTranslation } from "react-i18next";
import { useSettings } from "../../hooks/useSettings";
import { Input } from "../ui/Input";
import { SettingContainer } from "../ui/SettingContainer";

interface RecordingSizeLimitProps {
  descriptionMode?: "tooltip" | "inline";
  grouped?: boolean;
}

/**
 * Fork: the only history retention setting. Recordings are kept until they
 * take more than this much space; then the oldest are deleted first.
 */
export const RecordingSizeLimit: React.FC<RecordingSizeLimitProps> = ({
  descriptionMode = "inline",
  grouped = false,
}) => {
  const { t } = useTranslation();
  const { getSetting, updateSetting, isUpdating } = useSettings();
  const sizeLimitGb = getSetting("recording_size_limit_gb") ?? 10;

  const handleChange = (event: React.ChangeEvent<HTMLInputElement>) => {
    const value = parseInt(event.target.value, 10);
    if (!isNaN(value) && value >= 1) {
      updateSetting("recording_size_limit_gb", value);
    }
  };

  return (
    <SettingContainer
      title={t("settings.debug.recordingRetention.sizeLimitTitle")}
      description={t("settings.debug.recordingRetention.sizeLimitDescription")}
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
          onChange={handleChange}
          disabled={isUpdating("recording_size_limit_gb")}
          className="w-20"
        />
        {/* eslint-disable-next-line i18next/no-literal-string */}
        <span className="text-sm text-text">GB</span>
      </div>
    </SettingContainer>
  );
};
