//! Fork: learning from the user's corrections.
//!
//! A history entry can be corrected to what was really said. Comparing the
//! text Handy produced with the correction yields "wrong → right" pairs
//! (e.g. 编冶 → 编译, Vegan → Vega); counted over all corrected entries they
//! become suggestions the user can turn into custom words or replacement
//! rules. Replacement rules are applied to every new transcription.

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::chinese_script::is_han;

/// One "replace this with that" rule, applied to transcriptions as plain
/// text before they are saved and pasted.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Type)]
pub struct ReplacementRule {
    pub from: String,
    pub to: String,
}

/// A misrecognition seen in the user's corrections, with how often.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Type)]
pub struct CorrectionSuggestion {
    pub wrong: String,
    pub right: String,
    pub count: u32,
}

/// Longest side of a pair worth suggesting; longer differences are
/// rewrites, not misheard words.
const MAX_PAIR_CHARS: usize = 16;
/// Texts longer than this are not diffed (quadratic table).
const MAX_DIFF_CHARS: usize = 2000;

/// Applies `rules` to `text`, longest `from` first so a longer rule wins
/// over one it contains. Empty `from`s are ignored.
pub fn apply_rules(text: &str, rules: &[ReplacementRule]) -> String {
    let mut ordered: Vec<&ReplacementRule> = rules.iter().filter(|r| !r.from.is_empty()).collect();
    ordered.sort_by_key(|r| std::cmp::Reverse(r.from.chars().count()));
    let mut out = text.to_string();
    for rule in ordered {
        if out.contains(&rule.from) {
            out = out.replace(&rule.from, &rule.to);
        }
    }
    out
}

fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric()
}

/// Neither letters, digits nor Han: punctuation, spaces, symbols.
fn is_filler(c: char) -> bool {
    !(c.is_alphanumeric() || is_han(c))
}

/// The "wrong → right" pairs between what Handy wrote and the user's
/// correction, in order. Pure insertions or deletions (a dropped filler, a
/// missed word) are not pairs; neither are punctuation-only changes or
/// long rewrites.
pub fn diff_pairs(original: &str, corrected: &str) -> Vec<(String, String)> {
    let a: Vec<char> = original.chars().collect();
    let b: Vec<char> = corrected.chars().collect();
    let (n, m) = (a.len(), b.len());
    if n == 0 || m == 0 || n > MAX_DIFF_CHARS || m > MAX_DIFF_CHARS {
        return Vec::new();
    }

    // lcs[i][j]: longest common subsequence of a[i..] and b[j..].
    let mut lcs = vec![vec![0u16; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if a[i] == b[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }

    // Mostly different texts are a rewrite (or a different recording), not
    // a few misheard words: nothing to learn word by word.
    if (lcs[0][0] as usize) * 3 < n.max(m) {
        return Vec::new();
    }

    // Maximal runs of edits as (a_start, a_end, b_start, b_end).
    let mut hunks: Vec<(usize, usize, usize, usize)> = Vec::new();
    let (mut i, mut j) = (0, 0);
    let mut open: Option<(usize, usize, usize, usize)> = None;
    while i < n || j < m {
        if i < n && j < m && a[i] == b[j] {
            if let Some(h) = open.take() {
                hunks.push(h);
            }
            i += 1;
            j += 1;
            continue;
        }
        let h = open.get_or_insert((i, i, j, j));
        if j < m && (i == n || lcs[i][j + 1] >= lcs[i + 1][j]) {
            j += 1;
            h.3 = j;
        } else {
            i += 1;
            h.1 = i;
        }
    }
    if let Some(h) = open {
        hunks.push(h);
    }

    let mut pairs = Vec::new();
    // End of the text already covered by an earlier pair, on each side, so
    // a second edit inside the same word doesn't make a second pair.
    let (mut covered_a, mut covered_b) = (0, 0);
    for (mut as_, mut ae, mut bs, mut be) in hunks {
        // A change touching an English word stands for the whole word, on
        // each side (Cloud → Claude, Vega → Vegan).
        let touches_word = a[as_..ae]
            .iter()
            .chain(&b[bs..be])
            .any(|&c| is_word_char(c));
        if touches_word {
            while as_ > 0 && is_word_char(a[as_ - 1]) {
                as_ -= 1;
            }
            while bs > 0 && is_word_char(b[bs - 1]) {
                bs -= 1;
            }
            while ae < n && is_word_char(a[ae]) {
                ae += 1;
            }
            while be < m && is_word_char(b[be]) {
                be += 1;
            }
        }
        if as_ < covered_a || bs < covered_b {
            continue;
        }
        if as_ == ae || bs == be {
            continue; // pure insertion or deletion
        }
        // One Han character on its own is too ambiguous to replace
        // everywhere: keep a neighbour (编冶 → 编译, not 冶 → 译).
        if ae - as_ == 1 && be - bs == 1 && is_han(a[as_]) {
            if as_ > 0 && bs > 0 && a[as_ - 1] == b[bs - 1] && is_han(a[as_ - 1]) {
                as_ -= 1;
                bs -= 1;
            } else if ae < n && be < m && a[ae] == b[be] && is_han(a[ae]) {
                ae += 1;
                be += 1;
            }
        }

        covered_a = ae;
        covered_b = be;
        let wrong: String = a[as_..ae].iter().collect::<String>().trim().to_string();
        let right: String = b[bs..be].iter().collect::<String>().trim().to_string();
        if wrong.is_empty() || right.is_empty() || wrong == right {
            continue;
        }
        if wrong.chars().count() > MAX_PAIR_CHARS || right.chars().count() > MAX_PAIR_CHARS {
            continue;
        }
        let core = |s: &str| s.chars().filter(|&c| !is_filler(c)).collect::<String>();
        if core(&wrong) == core(&right) {
            continue; // only punctuation or spacing changed
        }
        pairs.push((wrong, right));
    }
    pairs
}

/// Counts pairs over many (original, corrected) texts, most frequent first,
/// leaving out pairs in `decided`.
pub fn suggestions<'a>(
    texts: impl IntoIterator<Item = (&'a str, &'a str)>,
    decided: &std::collections::HashSet<(String, String)>,
) -> Vec<CorrectionSuggestion> {
    let mut counts: std::collections::HashMap<(String, String), u32> = Default::default();
    for (original, corrected) in texts {
        for pair in diff_pairs(original, corrected) {
            if !decided.contains(&pair) {
                *counts.entry(pair).or_default() += 1;
            }
        }
    }
    let mut out: Vec<CorrectionSuggestion> = counts
        .into_iter()
        .map(|((wrong, right), count)| CorrectionSuggestion {
            wrong,
            right,
            count,
        })
        .collect();
    out.sort_by(|x, y| {
        y.count
            .cmp(&x.count)
            .then_with(|| x.wrong.cmp(&y.wrong))
            .then_with(|| x.right.cmp(&y.right))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(a: &str, b: &str) -> Vec<(String, String)> {
        diff_pairs(a, b)
    }

    fn p(w: &str, r: &str) -> (String, String) {
        (w.to_string(), r.to_string())
    }

    #[test]
    fn a_misheard_chinese_word_keeps_a_neighbour() {
        assert_eq!(pairs("编冶完成了", "编译完成了"), vec![p("编冶", "编译")]);
    }

    #[test]
    fn a_misheard_english_word_is_taken_whole() {
        assert_eq!(
            pairs("算出来的也是Vegan吗", "算出来的也是Vega吗"),
            vec![p("Vegan", "Vega")]
        );
        assert_eq!(
            pairs("用 Cloud Code 跑", "用 Claude Code 跑"),
            vec![p("Cloud", "Claude")]
        );
    }

    #[test]
    fn letters_added_or_dropped_inside_a_word() {
        assert_eq!(
            pairs("算出来的也是Vega吗", "算出来的也是Vegan吗"),
            vec![p("Vega", "Vegan")]
        );
        assert_eq!(
            pairs("戴上Airports耳机", "戴上AirPods耳机"),
            vec![p("Airports", "AirPods")]
        );
    }

    #[test]
    fn chinese_heard_as_a_different_script() {
        assert_eq!(pairs("也是维格吗", "也是Vega吗"), vec![p("维格", "Vega")]);
    }

    #[test]
    fn several_errors_in_one_sentence() {
        assert_eq!(
            pairs("C什么是无片的，Vega是有片的", "C是无偏的，Vega是有偏的"),
            vec![p("无片", "无偏"), p("有片", "有偏")]
        );
    }

    #[test]
    fn insertions_deletions_and_punctuation_are_not_pairs() {
        assert!(
            pairs("嗯我觉得可以", "我觉得可以").is_empty(),
            "dropped filler"
        );
        assert!(pairs("我觉得可以", "我觉得可以的").is_empty(), "added word");
        assert!(
            pairs("好的,我们走", "好的，我们走").is_empty(),
            "punctuation width"
        );
        assert!(pairs("一样", "一样").is_empty());
        assert!(pairs("", "什么").is_empty());
    }

    #[test]
    fn rewrites_are_not_pairs() {
        let long_wrong = "这是一段完全识别错误而且非常非常长的话语内容";
        assert!(pairs(long_wrong, "完全不同的另外一句").is_empty());
    }

    #[test]
    fn suggestions_count_across_entries_and_skip_decided() {
        let texts = [
            ("编冶完成", "编译完成"),
            ("又编冶了", "又编译了"),
            ("也是维格", "也是Vega"),
        ];
        let mut decided = std::collections::HashSet::new();
        let all = suggestions(texts.iter().copied(), &decided);
        assert_eq!(
            all,
            vec![
                CorrectionSuggestion {
                    wrong: "编冶".into(),
                    right: "编译".into(),
                    count: 2
                },
                CorrectionSuggestion {
                    wrong: "维格".into(),
                    right: "Vega".into(),
                    count: 1
                },
            ]
        );
        decided.insert(p("编冶", "编译"));
        assert_eq!(suggestions(texts.iter().copied(), &decided).len(), 1);
    }

    #[test]
    fn rules_apply_longest_first() {
        let rules = vec![
            ReplacementRule {
                from: "维格".into(),
                to: "Vega".into(),
            },
            ReplacementRule {
                from: "编冶".into(),
                to: "编译".into(),
            },
            ReplacementRule {
                from: "".into(),
                to: "x".into(),
            },
        ];
        assert_eq!(
            apply_rules("编冶完成，维格是有偏的", &rules),
            "编译完成，Vega是有偏的"
        );
        let nested = vec![
            ReplacementRule {
                from: "Claude".into(),
                to: "X".into(),
            },
            ReplacementRule {
                from: "Claude Code".into(),
                to: "CC".into(),
            },
        ];
        assert_eq!(
            apply_rules("用 Claude Code 和 Claude", &nested),
            "用 CC 和 X"
        );
    }
}
