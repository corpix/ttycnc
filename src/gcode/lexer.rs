use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Word {
    pub letter: char,
    pub value: f64,
}

impl Word {
    pub fn is(&self, letter: char, value: f64) -> bool {
        self.letter == letter && (self.value - value).abs() < 1e-6
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Block {
    pub words: Vec<Word>,
    pub comments: Vec<String>,
    pub text: String,
}

impl Block {
    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    pub fn get(&self, letter: char) -> Option<f64> {
        self.words
            .iter()
            .find(|w| w.letter == letter)
            .map(|w| w.value)
    }

    pub fn has(&self, letter: char, value: f64) -> bool {
        self.words.iter().any(|w| w.is(letter, value))
    }

    pub fn codes(&self, letter: char) -> impl Iterator<Item = f64> + '_ {
        self.words
            .iter()
            .filter(move |w| w.letter == letter)
            .map(|w| w.value)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum LexError {
    UnclosedComment,
    MissingValue(char),
    BadNumber(String),
    Unexpected(char),
}

impl fmt::Display for LexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnclosedComment => write!(f, "comment is not closed"),
            Self::MissingValue(c) => write!(f, "{c} has no number"),
            Self::BadNumber(s) => write!(f, "bad number {s:?}"),
            Self::Unexpected(c) => write!(f, "unexpected character {c:?}"),
        }
    }
}

pub fn parse(line: &str) -> Result<Block, LexError> {
    let mut block = Block::default();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '(' => {
                let mut comment = String::new();
                loop {
                    match chars.next() {
                        Some(')') => break,
                        Some(c) => comment.push(c),
                        None => return Err(LexError::UnclosedComment),
                    }
                }
                block.comments.push(comment.trim().to_string());
            }
            ';' => {
                block
                    .comments
                    .push(chars.collect::<String>().trim().to_string());
                break;
            }
            '%' if block.words.is_empty() => {}
            c if c.is_whitespace() => {}
            c if c.is_ascii_alphabetic() => {
                let letter = c.to_ascii_uppercase();
                let mut number = String::new();
                while let Some(&n) = chars.peek() {
                    if n.is_ascii_digit() || matches!(n, '.' | '-' | '+') {
                        number.push(n);
                        chars.next();
                    } else if n == ' ' || n == '\t' {
                        chars.next();
                    } else {
                        break;
                    }
                }
                if number.is_empty() {
                    return Err(LexError::MissingValue(letter));
                }
                let value = number
                    .parse::<f64>()
                    .map_err(|_| LexError::BadNumber(number.clone()))?;
                block.text.push(letter);
                block.text.push_str(&number);
                block.words.push(Word { letter, value });
            }
            c => return Err(LexError::Unexpected(c)),
        }
    }
    Ok(block)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_and_text() {
        let b = parse("n10 g1 x1.5 Y-2 f 300").unwrap();
        assert_eq!(b.text, "N10G1X1.5Y-2F300");
        assert_eq!(b.get('X'), Some(1.5));
        assert_eq!(b.get('Y'), Some(-2.0));
        assert_eq!(b.get('F'), Some(300.0));
        assert!(b.has('G', 1.0));
    }

    #[test]
    fn comments_are_kept_apart() {
        let b = parse("G0 X1 (move) Y2 ; rest of line").unwrap();
        assert_eq!(b.text, "G0X1Y2");
        assert_eq!(b.comments, vec!["move", "rest of line"]);
        assert!(parse("(only a comment)").unwrap().is_empty());
        assert!(parse("%").unwrap().is_empty());
        assert!(parse("").unwrap().is_empty());
    }

    #[test]
    fn decimal_codes() {
        let b = parse("G38.2 Z-5 F50").unwrap();
        assert!(b.has('G', 38.2));
        assert!(!b.has('G', 38.0));
    }

    #[test]
    fn errors() {
        assert_eq!(parse("G1 (oops"), Err(LexError::UnclosedComment));
        assert_eq!(parse("G1 X"), Err(LexError::MissingValue('X')));
        assert_eq!(parse("G1 X1-2"), Err(LexError::BadNumber("1-2".into())));
        assert_eq!(parse("G1 X#1"), Err(LexError::MissingValue('X')));
        assert_eq!(parse("#1=2"), Err(LexError::Unexpected('#')));
    }
}
