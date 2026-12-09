//! Fork: Chinese numerals written next to Latin letters become digits.
//!
//! Qwen3-ASR writes numbers in Chinese characters, which reads badly in
//! model names, ports and sizes: "一点七B", "N一百", "M 二", "二十四GB",
//! "三P". Whisper writes digits there. Only numbers touching a Latin letter
//! (directly or across one space) are changed, so ordinary Chinese ("一下",
//! "一点", "三点半", "两个") stays as it is. Found on 1297 recorded dictations,
//! 2026-12-08 (28 had such numbers; project PROBLEMS.md).

const DIGITS: &str = "零〇一二两三四五六七八九";
const UNITS: &str = "十百千万";

fn digit_value(c: char) -> Option<u64> {
    Some(match c {
        '零' | '〇' => 0,
        '一' => 1,
        '二' | '两' => 2,
        '三' => 3,
        '四' => 4,
        '五' => 5,
        '六' => 6,
        '七' => 7,
        '八' => 8,
        '九' => 9,
        _ => return None,
    })
}

/// Words that start with a numeral: in "P五一样" the 一 belongs to 一样,
/// in "三P零食" the 零 to 零食 (corpus, 2026-12-09).
const NUMERAL_WORDS: &[&str] = &[
    "一样", "一下", "一起", "一直", "一点", "一些", "一般", "一定", "一个", "一次", "一种", "一边",
    "一共", "一切", "一旦", "一向", "一致", "一路", "一会", "一天", "一块", "一张", "一把", "一条",
    "一堆", "一半", "一遍", "一口", "一眼", "两个", "两种", "两次", "两天", "两块", "两边", "两张",
    "两条", "零食", "零件", "零钱", "零售", "零星", "零散", "三个", "十分", "十足", "万一", "千万",
];

fn is_numeral(c: char) -> bool {
    DIGITS.contains(c) || UNITS.contains(c)
}

/// "二十四" -> 24, "一百二十八" -> 128, "十六" -> 16, "二四" -> "24".
fn integer(run: &[char]) -> String {
    if !run.iter().any(|c| UNITS.contains(*c)) {
        return run
            .iter()
            .filter_map(|c| digit_value(*c))
            .map(|d| d.to_string())
            .collect();
    }
    let (mut total, mut section, mut digit) = (0u64, 0u64, None::<u64>);
    for &c in run {
        if let Some(d) = digit_value(c) {
            digit = Some(d);
        } else if c == '万' {
            total += (section + digit.unwrap_or(0)) * 10_000;
            section = 0;
            digit = None;
        } else {
            let unit = match c {
                '十' => 10,
                '百' => 100,
                _ => 1000,
            };
            section += digit.unwrap_or(1) * unit;
            digit = None;
        }
    }
    (total + section + digit.unwrap_or(0)).to_string()
}

fn is_latin(c: char) -> bool {
    c.is_ascii_alphabetic()
}

fn is_han(c: char) -> bool {
    crate::chinese_script::is_han(c)
}

pub fn digits_next_to_latin(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        if !is_numeral(chars[i]) {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        // One number: numerals, then optionally 点 and digits.
        let start = i;
        while i < chars.len() && is_numeral(chars[i]) {
            i += 1;
        }
        let mut int_end = i;
        let starts_word = |k: usize| {
            chars.get(k).is_some_and(|next| {
                NUMERAL_WORDS.contains(&[chars[k - 1], *next].iter().collect::<String>().as_str())
            })
        };
        if starts_word(int_end)
            && !(chars[int_end] == '点'
                && chars
                    .get(int_end + 1)
                    .is_some_and(|c| digit_value(*c).is_some()))
        {
            int_end -= 1;
            i = int_end;
            if int_end == start {
                out.push(chars[start]);
                i += 1;
                continue;
            }
        }
        let mut frac_end = i;
        if i + 1 < chars.len() && chars[i] == '点' && digit_value(chars[i + 1]).is_some() {
            frac_end = i + 1;
            while frac_end < chars.len() && digit_value(chars[frac_end]).is_some() {
                frac_end += 1;
            }
        }
        let end = frac_end;
        let at = |k: Option<usize>| k.and_then(|k| chars.get(k).copied());
        let before = start.checked_sub(1);
        let latin_left = at(before).is_some_and(is_latin)
            || (at(before) == Some(' ') && at(start.checked_sub(2)).is_some_and(is_latin));
        let latin_right = at(Some(end)).is_some_and(is_latin)
            || (at(Some(end)) == Some(' ') && at(Some(end + 1)).is_some_and(is_latin));
        // "Linux 两个", "Strokes 一张": a single numeral after a word and
        // before Chinese is a count. After a short code ("M 二上面", "GQ二硬盘")
        // it is part of a name.
        let left_word_len = {
            let mut k = start;
            if k > 0 && chars[k - 1] == ' ' {
                k -= 1;
            }
            chars[..k]
                .iter()
                .rev()
                .take_while(|c| is_latin(**c))
                .count()
        };
        let lone_count = end - start == 1 && left_word_len > 2 && at(Some(end)).is_some_and(is_han);
        let convert = latin_right || (latin_left && !lone_count);
        if convert {
            out.push_str(&integer(&chars[start..int_end]));
            if frac_end > int_end {
                out.push('.');
                out.extend(
                    chars[int_end + 1..frac_end]
                        .iter()
                        .filter_map(|c| digit_value(*c))
                        .map(|d| char::from(b'0' + d as u8)),
                );
            }
        } else {
            out.extend(&chars[start..end]);
        }
        i = end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_touching_latin_letters_become_digits() {
        // Real Qwen3-ASR outputs, 2026-12-08.
        for (input, expected) in [
            ("那我切到一点七B再试一下。", "那我切到1.7B再试一下。"),
            ("用零点六B的模型", "用0.6B的模型"),
            ("连接 N 一百去操作", "连接 N 100去操作"),
            ("在这个 M 二上面", "在这个 M 2上面"),
            ("二十四GB内存", "24GB内存"),
            ("一百二十 GB 的盘", "120 GB 的盘"),
            ("十六G显存", "16G显存"),
            ("三P的工人", "3P的工人"),
            ("三P零食混元", "3P零食混元"),
            ("HDMI 二", "HDMI 2"),
            ("排名 top 三十", "排名 top 30"),
            ("买了一千 U", "买了1000 U"),
            ("P五一", "P51"),
            ("P五一样粗细", "P5一样粗细"),
            ("写的还是n 零和这个t", "写的还是n 0和这个t"),
            ("P一P三也行", "P1P3也行"),
            ("Kingston那块GQ二硬盘", "Kingston那块GQ2硬盘"),
        ] {
            assert_eq!(digits_next_to_latin(input), expected, "{input}");
        }
    }

    #[test]
    fn ordinary_chinese_numbers_stay() {
        for input in [
            "你帮我看一下",
            "大概三百毫秒左右",
            "下午三点半开会",
            "一点也不慢",
            "Linux 两个版本",
            "The Strokes 一张专辑",
            "Plex 一直在扫描",
            "千问模型",
            "P一点也不",
            "",
        ] {
            assert_eq!(digits_next_to_latin(input), input, "{input}");
        }
    }

    #[test]
    fn integers_read_like_chinese() {
        let int = |s: &str| integer(&s.chars().collect::<Vec<_>>());
        assert_eq!(int("十"), "10");
        assert_eq!(int("十六"), "16");
        assert_eq!(int("二十四"), "24");
        assert_eq!(int("一百零八"), "108");
        assert_eq!(int("两千三百万"), "23000000");
        assert_eq!(int("二四"), "24");
    }
}
