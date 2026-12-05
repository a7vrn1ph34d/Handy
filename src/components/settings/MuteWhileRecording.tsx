import React from "react";
import { useTranslation } from "react-i18next";
import { ToggleSwitch } from "../ui/ToggleSwitch";
import { Slider } from "../ui/Slider";
import { useSettings } from "../../hooks/useSettings";

interface MuteWhileRecordingToggleProps {
  descriptionMode?: "inline" | "tooltip";
  grouped?: boolean;
}

export const MuteWhileRecording: React.FC<MuteWhileRecordingToggleProps> =
  React.memo(({ descriptionMode = "tooltip", grouped = false }) => {
    const { t } = useTranslation();
    const { getSetting, updateSetting, isUpdating } = useSettings();

    const muteEnabled = getSetting("mute_while_recording") ?? false;
    // Fork: how far to turn the volume down; 0 mutes.
    const percent = getSetting("recording_volume_percent") ?? 0;

    return (
      <>
        <ToggleSwitch
          checked={muteEnabled}
          onChange={(enabled) =>
            updateSetting("mute_while_recording", enabled)
          }
          isUpdating={isUpdating("mute_while_recording")}
          label={t("settings.debug.muteWhileRecording.label")}
          description={t("settings.debug.muteWhileRecording.description")}
          descriptionMode={descriptionMode}
          grouped={grouped}
        />
        {muteEnabled && (
          <Slider
            value={percent}
            onChange={(value: number) =>
              updateSetting("recording_volume_percent", Math.round(value))
            }
            min={0}
            max={90}
            step={5}
            label={t("settings.debug.recordingVolume.title")}
            description={t("settings.debug.recordingVolume.description")}
            descriptionMode={descriptionMode}
            grouped={grouped}
            formatValue={(value) =>
              Math.round(value) === 0
                ? t("settings.debug.recordingVolume.muted")
                : `${Math.round(value)}%`
            }
          />
        )}
      </>
    );
  });
