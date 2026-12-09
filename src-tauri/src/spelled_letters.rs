//! Fork: letters spelled out one by one are written as one word.
//!
//! Qwen3-ASR 1.7B writes letters read one at a time with spaces between
//! them, and puts a space between a code letter and its number:
//! "H D M I 2", "24 G B", "1 T B", "M 5芯片", "0.6 B" (read test 03,
//! 2026-12-09; project PROBLEMS.md). This joins runs of single capital
//! letters ("HDMI"), a single capital letter with the number after it
//! ("M5"), and a number with a short capital unit after it ("24GB").
//! Lowercase letters are left alone, so English words like "a" and
//! formulas like "n 0" are untouched.

#[derive(Clone, Debug, PartialEq)]
enum Token {
    /// A run of ASCII letters.
    Word(String),
    /// Digits, with decimal points between digits ("24.04").
    Number(String),
    /// Exactly one ASCII space.
    Space,
    Other(char),
}

fn tokenize(text: &str) -> Vec<Token> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let start = i;
        if c.is_ascii_alphabetic() {
            while i < chars.len() && chars[i].is_ascii_alphabetic() {
                i += 1;
            }
            tokens.push(Token::Word(chars[start..i].iter().collect()));
        } else if c.is_ascii_digit() {
            while i < chars.len()
                && (chars[i].is_ascii_digit()
                    || (chars[i] == '.' && chars.get(i + 1).is_some_and(char::is_ascii_digit)))
            {
                i += 1;
            }
            tokens.push(Token::Number(chars[start..i].iter().collect()));
        } else if c == ' ' && chars.get(i + 1) != Some(&' ') && (i == 0 || chars[i - 1] != ' ') {
            tokens.push(Token::Space);
            i += 1;
        } else {
            tokens.push(Token::Other(c));
            i += 1;
        }
    }
    tokens
}

fn is_capital_letter(token: &Token) -> bool {
    matches!(token, Token::Word(w) if w.len() == 1 && w.chars().all(|c| c.is_ascii_uppercase()))
}

/// A short unit after a number: "G", "GB", "TB", "B", "U", "P".
fn is_capital_unit(token: &Token) -> bool {
    matches!(token, Token::Word(w) if w.len() <= 2 && w.chars().all(|c| c.is_ascii_uppercase()))
}

pub fn join_spelled_letters(text: &str) -> String {
    let tokens = tokenize(text);

    // "H D M I" -> "HDMI": two or more single capitals, one space apart.
    let mut joined: Vec<Token> = Vec::with_capacity(tokens.len());
    let mut i = 0;
    while i < tokens.len() {
        if is_capital_letter(&tokens[i])
            && tokens.get(i + 1) == Some(&Token::Space)
            && tokens.get(i + 2).is_some_and(is_capital_letter)
        {
            let mut word = String::new();
            while let Some(Token::Word(w)) = tokens.get(i).filter(|t| is_capital_letter(t)) {
                word.push_str(w);
                if tokens.get(i + 1) == Some(&Token::Space)
                    && tokens.get(i + 2).is_some_and(is_capital_letter)
                {
                    i += 2;
                } else {
                    i += 1;
                    break;
                }
            }
            joined.push(Token::Word(word));
        } else {
            joined.push(tokens[i].clone());
            i += 1;
        }
    }

    // Drop the space in "M 5" and "24 GB".
    let mut out = String::with_capacity(text.len());
    for (k, token) in joined.iter().enumerate() {
        match token {
            Token::Space => {
                let at = |offset: isize| k.checked_add_signed(offset).and_then(|p| joined.get(p));
                let is_number = |t: Option<&Token>| matches!(t, Some(Token::Number(_)));
                let is_word = |t: Option<&Token>| matches!(t, Some(Token::Word(_)));
                // "M 5", but not "24 G 5".
                let letter_then_number =
                    at(-1).is_some_and(is_capital_letter) && !is_number(at(-2)) && is_number(at(1));
                // "24 GB", but not "30 GB left" (English around it).
                let number_then_unit = is_number(at(-1))
                    && at(1).is_some_and(is_capital_unit)
                    && !is_word(at(2))
                    && !(at(2) == Some(&Token::Space) && is_word(at(3)));
                if !(letter_then_number || number_then_unit) {
                    out.push(' ');
                }
            }
            Token::Word(w) | Token::Number(w) => out.push_str(w),
            Token::Other(c) => out.push(*c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spelled_letters_are_joined() {
        // Qwen3-ASR 1.7B on read test 03, 2026-12-09.
        for (input, expected) in [
            ("显示器连的是 H D M I 2。", "显示器连的是 HDMI 2。"),
            ("内存24 G B，硬盘1 T B。", "内存24GB，硬盘1TB。"),
            ("这台电脑是 M 5芯片", "这台电脑是 M5芯片"),
            ("从0.6 B 换成1.7 B，识别", "从0.6B 换成1.7B，识别"),
            ("有 T 2芯片", "有 T2芯片"),
            (
                "我想要 P 5和 C 3这两种，F 4那个",
                "我想要 P5和 C3这两种，F4那个",
            ),
            ("显存24 G，跑7 B 模型", "显存24G，跑7B 模型"),
            ("连接 N 100去操作", "连接 N100去操作"),
            ("装 W S D D 它也能", "装 WSDD 它也能"),
        ] {
            assert_eq!(join_spelled_letters(input), expected, "{input}");
        }
    }

    #[test]
    fn words_and_lowercase_stay() {
        for input in [
            "I have a b c in mind",
            "写的还是n 0和这个t",
            "Linux 两个发行版",
            "Ubuntu 24.04 用着最顺手",
            "每人查 top 30 的结果",
            "RTX 4090",
            "HDMI 2",
            "MacBook Pro 有 T2 芯片",
            "I think A is better",
            "大约 30 GB left",
            "  两个空格 A  B ",
            "",
        ] {
            assert_eq!(join_spelled_letters(input), input, "{input}");
        }
    }
}
