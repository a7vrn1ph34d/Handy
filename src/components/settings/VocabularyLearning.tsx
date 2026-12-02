import React, { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { ArrowRight, Trash2 } from "lucide-react";
import {
  commands,
  events,
  type CorrectionSuggestion,
  type ReplacementRule,
} from "@/bindings";
import { useSettings } from "../../hooks/useSettings";
import { notify } from "@/stores/noticeStore";
import { Button } from "../ui/Button";
import { Input } from "../ui/Input";
import { SettingContainer } from "../ui/SettingContainer";

interface VocabularyLearningProps {
  descriptionMode?: "tooltip" | "inline";
  grouped?: boolean;
}

/**
 * Fork: turns the user's corrections in History into custom words and
 * replacement rules, and lists the rules applied to every transcription.
 */
export const VocabularyLearning: React.FC<VocabularyLearningProps> = ({
  descriptionMode = "tooltip",
  grouped = true,
}) => {
  const { t } = useTranslation();
  const { getSetting, updateSetting } = useSettings();
  const rules: ReplacementRule[] = getSetting("replacement_rules") ?? [];
  const customWords: string[] = getSetting("custom_words") ?? [];
  const [suggestions, setSuggestions] = useState<CorrectionSuggestion[]>([]);
  const [newFrom, setNewFrom] = useState("");
  const [newTo, setNewTo] = useState("");

  const loadSuggestions = useCallback(async () => {
    const result = await commands.getCorrectionSuggestions();
    if (result.status === "ok") setSuggestions(result.data);
  }, []);

  useEffect(() => {
    void loadSuggestions();
    // A correction saved in History changes the suggestions.
    const unlisten = events.historyUpdatePayload.listen(() => {
      void loadSuggestions();
    });
    return () => {
      unlisten.then((fn) => fn());
    };
  }, [loadSuggestions]);

  const saveRules = (next: ReplacementRule[]) =>
    updateSetting("replacement_rules", next);

  const decide = async (
    s: CorrectionSuggestion,
    decision: "rule" | "word" | "dismissed",
  ) => {
    const result = await commands.decideCorrectionSuggestion(
      s.wrong,
      s.right,
      decision,
    );
    if (result.status === "error") {
      notify({ title: t("settings.vocabulary.error") });
      return;
    }
    setSuggestions((prev) =>
      prev.filter((x) => !(x.wrong === s.wrong && x.right === s.right)),
    );
  };

  const addAsRule = async (s: CorrectionSuggestion) => {
    if (!rules.some((r) => r.from === s.wrong)) {
      await saveRules([...rules, { from: s.wrong, to: s.right }]);
    }
    await decide(s, "rule");
  };

  const addAsWord = async (s: CorrectionSuggestion) => {
    if (!customWords.includes(s.right)) {
      await updateSetting("custom_words", [...customWords, s.right]);
    }
    await decide(s, "word");
  };

  const addRule = async () => {
    const from = newFrom.trim();
    const to = newTo.trim();
    if (!from) return;
    await saveRules([...rules.filter((r) => r.from !== from), { from, to }]);
    setNewFrom("");
    setNewTo("");
  };

  const removeRule = (from: string) =>
    saveRules(rules.filter((r) => r.from !== from));

  return (
    <>
      <SettingContainer
        title={t("settings.vocabulary.suggestions.title")}
        description={t("settings.vocabulary.suggestions.description")}
        descriptionMode={descriptionMode}
        grouped={grouped}
        layout="stacked"
      >
        {suggestions.length === 0 ? (
          <p className="text-sm text-ink-3">
            {t("settings.vocabulary.suggestions.empty")}
          </p>
        ) : (
          <div className="flex flex-col divide-y divide-line">
            {suggestions.map((s) => (
              <div
                key={`${s.wrong}\u0000${s.right}`}
                className="flex items-center justify-between gap-3 py-2"
              >
                <div className="flex items-center gap-2 min-w-0 text-sm">
                  <span className="text-ink-3 line-through truncate">
                    {s.wrong}
                  </span>
                  <ArrowRight width={14} height={14} className="shrink-0" />
                  <span className="font-medium truncate">{s.right}</span>
                  <span className="text-xs text-ink-3 shrink-0">
                    {t("settings.vocabulary.suggestions.count", {
                      count: s.count,
                    })}
                  </span>
                </div>
                <div className="flex items-center gap-1 shrink-0">
                  <Button size="sm" onClick={() => addAsRule(s)}>
                    {t("settings.vocabulary.suggestions.addRule")}
                  </Button>
                  <Button
                    size="sm"
                    variant="secondary"
                    onClick={() => addAsWord(s)}
                  >
                    {t("settings.vocabulary.suggestions.addWord")}
                  </Button>
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() => decide(s, "dismissed")}
                  >
                    {t("settings.vocabulary.suggestions.dismiss")}
                  </Button>
                </div>
              </div>
            ))}
          </div>
        )}
      </SettingContainer>

      <SettingContainer
        title={t("settings.vocabulary.rules.title")}
        description={t("settings.vocabulary.rules.description")}
        descriptionMode={descriptionMode}
        grouped={grouped}
        layout="stacked"
      >
        <div className="flex flex-col gap-2">
          {rules.map((r) => (
            <div
              key={r.from}
              className="flex items-center justify-between gap-3 text-sm"
            >
              <div className="flex items-center gap-2 min-w-0">
                <span className="truncate">{r.from}</span>
                <ArrowRight width={14} height={14} className="shrink-0" />
                <span className="font-medium truncate">{r.to}</span>
              </div>
              <Button
                size="sm"
                variant="ghost"
                onClick={() => removeRule(r.from)}
                title={t("settings.vocabulary.rules.remove")}
              >
                <Trash2 width={14} height={14} />
              </Button>
            </div>
          ))}
          <div className="flex items-center gap-2">
            <Input
              value={newFrom}
              onChange={(e) => setNewFrom(e.target.value)}
              placeholder={t("settings.vocabulary.rules.fromPlaceholder")}
              className="flex-1"
            />
            <ArrowRight width={14} height={14} className="shrink-0" />
            <Input
              value={newTo}
              onChange={(e) => setNewTo(e.target.value)}
              placeholder={t("settings.vocabulary.rules.toPlaceholder")}
              className="flex-1"
            />
            <Button size="sm" onClick={addRule} disabled={!newFrom.trim()}>
              {t("settings.vocabulary.rules.add")}
            </Button>
          </div>
        </div>
      </SettingContainer>
    </>
  );
};
