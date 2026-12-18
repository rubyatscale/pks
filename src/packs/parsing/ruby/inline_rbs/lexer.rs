// Derived from the lexer of RBS (https://github.com/ruby/rbs, src/lexer.re).
// Copyright (C) 2019 Soutaro Matsumoto. All rights reserved.
// Used under the 2-clause BSD license, see LICENSE-RBS.

//! A lexer for the text of an inline RBS annotation, ported from RBS 4.3's
//! `src/lexer.re`.
//!
//! The parser has to accept what RBS accepts, so its quirks stay: RBS lexes
//! `name:String` as a name and a symbol, and rejects it. Where re2c takes the
//! longest match, so does this.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    // What the parser's `current` is before its first advance
    Null,
    Eof,
    Error,
    Trivia,

    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Comma,
    Bar,
    Hat,
    Amp,
    Question,
    Star,
    Star2,
    Dot,
    Dot3,
    Arrow,
    FatArrow,
    Eq,
    Colon,
    Colon2,
    Lt,
    Gt,
    /// `[]`
    ArefOpr,
    /// The ones that are not a token of their own, as `==` and `%`
    Operator,

    /// `Foo`
    UIdent,
    /// `foo`
    LIdent,
    /// `_Foo`
    ULIdent,
    /// `_foo`
    ULLIdent,
    /// One that opens with a character that is not ASCII
    NonAsciiIdent,
    /// `foo!`
    BangIdent,
    /// `foo=`
    EqIdent,
    /// `` `foo` ``
    QIdent,
    /// `@foo`
    AIdent,
    /// `@@foo`
    A2Ident,
    /// `$foo`
    GIdent,

    Integer,
    DqString,
    SqString,
    Symbol,
    DqSymbol,
    SqSymbol,
    /// `%a{...}`
    Annotation,
    /// `-- ...`, up to the end of the text
    InlineComment,

    KAlias,
    KAs,
    KAtRbs,
    KAttrAccessor,
    KAttrReader,
    KAttrWriter,
    KBool,
    KBot,
    KClass,
    KClassAlias,
    KDef,
    KEnd,
    KExtend,
    KFalse,
    KIn,
    KInclude,
    KInstance,
    KInterface,
    KModule,
    KModuleAlias,
    KModuleSelf,
    KNil,
    KOut,
    KPrepend,
    KPrivate,
    KPublic,
    KReturn,
    KSelf,
    KSingleton,
    KSkip,
    KTodo,
    KTop,
    KTrue,
    KType,
    KUnchecked,
    KUntyped,
    KUse,
    KVoid,
}

impl Kind {
    /// The keywords that RBS lets name a keyword argument, a record key, and
    /// the parameter of a method type
    fn is_keyword(self) -> bool {
        self.is_param_name_keyword()
            || matches!(self, Kind::KSkip | Kind::KReturn)
    }

    /// The keywords that can name a parameter in `@rbs name: Type`
    pub(super) fn is_param_name_keyword(self) -> bool {
        use Kind::*;
        matches!(
            self,
            KBool
                | KBot
                | KClass
                | KFalse
                | KInstance
                | KInterface
                | KNil
                | KSelf
                | KSingleton
                | KTop
                | KTrue
                | KVoid
                | KType
                | KUnchecked
                | KIn
                | KOut
                | KEnd
                | KDef
                | KInclude
                | KExtend
                | KPrepend
                | KAlias
                | KModule
                | KAttrReader
                | KAttrWriter
                | KAttrAccessor
                | KPublic
                | KPrivate
                | KUntyped
                | KUse
                | KAs
                | KTodo
        )
    }

    pub(super) fn is_keyword_token(self) -> bool {
        matches!(
            self,
            Kind::LIdent
                | Kind::UIdent
                | Kind::ULIdent
                | Kind::ULLIdent
                | Kind::NonAsciiIdent
                | Kind::QIdent
                | Kind::BangIdent
        ) || self.is_keyword()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Token {
    pub kind: Kind,
    /// Byte offsets in the text
    pub start: usize,
    pub end: usize,
}

impl Token {
    pub(super) const NULL: Token = Token {
        kind: Kind::Null,
        start: 0,
        end: 0,
    };
}

/// The tokens of `text`, without whitespace and comments. As in RBS, the text
/// ends at its first NUL.
pub(super) fn tokenize(text: &str) -> Vec<Token> {
    let mut lexer = Lexer {
        text,
        bytes: text.as_bytes(),
        pos: 0,
    };
    let mut tokens = vec![];
    loop {
        let token = lexer.next_token();
        match token.kind {
            Kind::Eof => {
                tokens.push(token);
                return tokens;
            }
            Kind::Trivia => {}
            _ => tokens.push(token),
        }
    }
}

struct Lexer<'a> {
    text: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

const SYMBOL_OPERATORS: [&str; 28] = [
    ":|", ":&", ":/", ":%", ":~", ":`", ":^", ":==", ":=~", ":===", ":!",
    ":!=", ":!~", ":<", ":<=", ":<<", ":<=>", ":>", ":>=", ":>>", ":-", ":-@",
    ":+", ":+@", ":*", ":**", ":[]", ":[]=",
];

impl Lexer<'_> {
    fn next_token(&mut self) -> Token {
        let start = self.pos;
        let (kind, len) = self.scan(start);
        self.pos = start + len;
        Token {
            kind,
            start,
            end: self.pos,
        }
    }

    fn byte(&self, at: usize) -> u8 {
        self.bytes.get(at).copied().unwrap_or(0)
    }

    fn starts_with(&self, at: usize, prefix: &str) -> bool {
        self.bytes[at.min(self.bytes.len())..].starts_with(prefix.as_bytes())
    }

    fn char_at(&self, at: usize) -> Option<char> {
        self.text.get(at..)?.chars().next()
    }

    fn scan(&self, at: usize) -> (Kind, usize) {
        let b = self.byte(at);
        if at >= self.bytes.len() || b == 0 {
            return (Kind::Eof, 0);
        }
        match b {
            b' ' | b'\t' => {
                let mut end = at;
                while matches!(self.byte(end), b' ' | b'\t') {
                    end += 1;
                }
                (Kind::Trivia, end - at)
            }
            b'\r' | b'\n' => (Kind::Trivia, 1),
            b'(' => (Kind::LParen, 1),
            b')' => (Kind::RParen, 1),
            b']' => (Kind::RBracket, 1),
            b'{' => (Kind::LBrace, 1),
            b'}' => (Kind::RBrace, 1),
            b',' => (Kind::Comma, 1),
            b'|' => (Kind::Bar, 1),
            b'^' => (Kind::Hat, 1),
            b'&' => (Kind::Amp, 1),
            b'?' => (Kind::Question, 1),
            b'[' => {
                if self.starts_with(at, "[]=") {
                    (Kind::Operator, 3)
                } else if self.starts_with(at, "[]") {
                    (Kind::ArefOpr, 2)
                } else {
                    (Kind::LBracket, 1)
                }
            }
            b'*' => {
                if self.starts_with(at, "**") {
                    (Kind::Star2, 2)
                } else {
                    (Kind::Star, 1)
                }
            }
            b'.' => {
                if self.starts_with(at, "...") {
                    (Kind::Dot3, 3)
                } else {
                    (Kind::Dot, 1)
                }
            }
            b'`' => self.scan_backtick(at),
            b'-' => self.scan_minus(at),
            b'+' => {
                if self.byte(at + 1).is_ascii_digit() {
                    (Kind::Integer, self.number_len(at + 1) + 1)
                } else if self.starts_with(at, "+@") {
                    (Kind::Operator, 2)
                } else {
                    (Kind::Operator, 1)
                }
            }
            b'=' => {
                if self.starts_with(at, "===") {
                    (Kind::Operator, 3)
                } else if self.starts_with(at, "==")
                    || self.starts_with(at, "=~")
                {
                    (Kind::Operator, 2)
                } else if self.starts_with(at, "=>") {
                    (Kind::FatArrow, 2)
                } else {
                    (Kind::Eq, 1)
                }
            }
            b'<' => {
                if self.starts_with(at, "<=>") {
                    (Kind::Operator, 3)
                } else if self.starts_with(at, "<=")
                    || self.starts_with(at, "<<")
                {
                    (Kind::Operator, 2)
                } else {
                    (Kind::Lt, 1)
                }
            }
            b'>' => {
                if self.starts_with(at, ">=") || self.starts_with(at, ">>") {
                    (Kind::Operator, 2)
                } else {
                    (Kind::Gt, 1)
                }
            }
            b'!' => {
                if self.starts_with(at, "!=") || self.starts_with(at, "!~") {
                    (Kind::Operator, 2)
                } else {
                    (Kind::Operator, 1)
                }
            }
            b'~' | b'/' => (Kind::Operator, 1),
            b'%' => self.scan_percent(at),
            b'#' => self.scan_comment(at),
            b':' => self.scan_colon(at),
            b'"' => match self.dq_string_len(at) {
                Some(len) => (Kind::DqString, len),
                None => (Kind::Error, 1),
            },
            b'\'' => match self.sq_string_len(at) {
                Some(len) => (Kind::SqString, len),
                None => (Kind::Error, 1),
            },
            b'@' => self.scan_at(at),
            b'$' => match self.global_ident_len(at + 1) {
                Some(len) => (Kind::GIdent, len + 1),
                None => (Kind::Error, 1),
            },
            b'0'..=b'9' => (Kind::Integer, self.number_len(at)),
            _ => match self.char_at(at) {
                Some(c) if is_ident_start(c) => self.scan_ident(at),
                Some(c) => (Kind::Error, c.len_utf8()),
                None => (Kind::Error, 1),
            },
        }
    }

    fn number_len(&self, at: usize) -> usize {
        let mut end = at + 1;
        while matches!(self.byte(end), b'0'..=b'9' | b'_') {
            end += 1;
        }
        end - at
    }

    fn scan_backtick(&self, at: usize) -> (Kind, usize) {
        // "`" [^ :\x00] [^`\x00]* "`"
        let Some(first) = self.char_at(at + 1) else {
            return (Kind::Operator, 1);
        };
        if matches!(first, ' ' | ':' | '\0') {
            return (Kind::Operator, 1);
        }
        let mut end = at + 1 + first.len_utf8();
        loop {
            match self.byte(end) {
                b'`' => return (Kind::QIdent, end + 1 - at),
                0 => return (Kind::Operator, 1),
                _ => end += 1,
            }
        }
    }

    fn scan_minus(&self, at: usize) -> (Kind, usize) {
        if self.starts_with(at, "--") {
            // "--" [^\x00]*
            let mut end = at + 2;
            while end < self.bytes.len() && self.bytes[end] != 0 {
                end += 1;
            }
            (Kind::InlineComment, end - at)
        } else if self.starts_with(at, "->") {
            (Kind::Arrow, 2)
        } else if self.byte(at + 1).is_ascii_digit() {
            (Kind::Integer, self.number_len(at + 1) + 1)
        } else if self.starts_with(at, "-@") {
            (Kind::Operator, 2)
        } else {
            (Kind::Operator, 1)
        }
    }

    fn scan_percent(&self, at: usize) -> (Kind, usize) {
        // "%a{" [^}\x00]* "}", and the same with (), [], || and <>
        if self.byte(at + 1) == b'a' {
            let close = match self.byte(at + 2) {
                b'{' => Some(b'}'),
                b'(' => Some(b')'),
                b'[' => Some(b']'),
                b'|' => Some(b'|'),
                b'<' => Some(b'>'),
                _ => None,
            };
            if let Some(close) = close {
                let mut end = at + 3;
                loop {
                    match self.byte(end) {
                        0 => break,
                        b if b == close => {
                            return (Kind::Annotation, end + 1 - at);
                        }
                        _ => end += 1,
                    }
                }
            }
        }
        (Kind::Operator, 1)
    }

    /// `#` up to the end of the line, or a NUL or a U+FFFD
    fn scan_comment(&self, at: usize) -> (Kind, usize) {
        let mut end = at + 1;
        while let Some(c) = self.char_at(end) {
            if matches!(c, '\n' | '\0' | '\u{FFFD}') {
                break;
            }
            end += c.len_utf8();
        }
        (Kind::Trivia, end - at)
    }

    fn scan_at(&self, at: usize) -> (Kind, usize) {
        if self.starts_with(at, "@@") {
            if let Some(len) = self.ident_len(at + 2) {
                return (Kind::A2Ident, len + 2);
            }
        } else if let Some(len) = self.ident_len(at + 1) {
            // `@rbs` is also a name for an instance variable, and the keyword
            // comes first
            if &self.text[at..at + 1 + len] == "@rbs" {
                return (Kind::KAtRbs, 4);
            }
            return (Kind::AIdent, len + 1);
        }
        (Kind::Error, 1)
    }

    fn ident_len(&self, at: usize) -> Option<usize> {
        let first = self.char_at(at)?;
        if !is_ident_start(first) {
            return None;
        }
        let mut end = at;
        while let Some(c) = self.char_at(end) {
            if !is_ident_char(c) {
                break;
            }
            end += c.len_utf8();
        }
        (end > at).then_some(end - at)
    }

    fn scan_colon(&self, at: usize) -> (Kind, usize) {
        let mut best = if self.starts_with(at, "::") {
            (Kind::Colon2, 2)
        } else {
            (Kind::Colon, 1)
        };
        let mut consider = |kind: Kind, len: usize| {
            if len > best.1 {
                best = (kind, len);
            }
        };

        match self.byte(at + 1) {
            b'"' => {
                if let Some(len) = self.dq_string_len(at + 1) {
                    consider(Kind::DqSymbol, len + 1);
                }
            }
            b'\'' => {
                if let Some(len) = self.sq_string_len(at + 1) {
                    consider(Kind::SqSymbol, len + 1);
                }
            }
            _ => {}
        }

        // ":" "@"{0,2} ident_start ident_char* [!?=]?
        let mut name_at = at + 1;
        while name_at < at + 3 && self.byte(name_at) == b'@' {
            name_at += 1;
        }
        for start in at + 1..=name_at {
            if let Some(len) = self.ident_len(start) {
                let mut end = start + len;
                if matches!(self.byte(end), b'!' | b'?' | b'=') {
                    end += 1;
                }
                consider(Kind::Symbol, end - at);
            }
        }

        if self.byte(at + 1) == b'$' {
            if let Some(len) = self.global_ident_len(at + 2) {
                consider(Kind::Symbol, len + 2);
            }
        }
        for operator in SYMBOL_OPERATORS {
            if self.starts_with(at, operator) {
                consider(Kind::Symbol, operator.len());
            }
        }
        best
    }

    fn global_ident_len(&self, at: usize) -> Option<usize> {
        let mut best = 0;

        let mut digits = 0;
        while self.byte(at + digits).is_ascii_digit() {
            digits += 1;
        }
        best = best.max(digits);

        if self.byte(at) == b'-'
            && (self.byte(at + 1).is_ascii_alphanumeric()
                || self.byte(at + 1) == b'_')
        {
            best = best.max(2);
        }

        if b"~*$?!@\\/;,.=:<>\"&'`+".contains(&self.byte(at)) {
            best = best.max(1);
        }

        let mut end = at;
        while let Some(c) = self.char_at(end) {
            let punctuation = b" \t\r\n:;=.,!\"$%&()*+~|\\'[]{}/<>^\0";
            if c.is_ascii() && punctuation.contains(&(c as u8)) {
                break;
            }
            end += c.len_utf8();
        }
        best = best.max(end - at);

        (best > 0).then_some(best)
    }

    /// `"..."`, with the escapes `\uXXXX`, `\xXX` and `\` plus any character
    fn dq_string_len(&self, at: usize) -> Option<usize> {
        let mut i = at + 1;
        loop {
            match self.byte(i) {
                0 => return None,
                b'"' => return Some(i + 1 - at),
                b'\\' => {
                    let next = self.char_at(i + 1)?;
                    match next {
                        'u' => {
                            let hex = (i + 2..i + 6)
                                .all(|j| self.byte(j).is_ascii_hexdigit());
                            if !hex {
                                return None;
                            }
                            i += 6;
                        }
                        'x' => {
                            if !self.byte(i + 2).is_ascii_hexdigit() {
                                return None;
                            }
                            i += 3;
                            if self.byte(i).is_ascii_hexdigit() {
                                i += 1;
                            }
                        }
                        '\0' => return None,
                        c => i += 1 + c.len_utf8(),
                    }
                }
                _ => {
                    i += self.char_at(i)?.len_utf8();
                }
            }
        }
    }

    /// `'...'`. A quote after a `\` ends the string or is in it: the longest wins.
    fn sq_string_len(&self, at: usize) -> Option<usize> {
        let mut best = None;
        let mut from = at + 1;
        loop {
            let mut quote = from;
            loop {
                match self.byte(quote) {
                    0 => return best,
                    b'\'' => break,
                    _ => quote += 1,
                }
            }
            best = Some(quote + 1 - at);
            if quote > at + 1 && self.byte(quote - 1) == b'\\' {
                from = quote + 1;
            } else {
                return best;
            }
        }
    }

    fn scan_ident(&self, at: usize) -> (Kind, usize) {
        let len = self
            .ident_len(at)
            .expect("the caller saw the start of an identifier");
        let end = at + len;
        let word = &self.text[at..end];

        // `class-alias` and the like are longer than `class`, so they win
        let hyphenated = match word {
            "class" if self.starts_with(end, "-alias") => {
                Some((Kind::KClassAlias, 6))
            }
            "module" if self.starts_with(end, "-alias") => {
                Some((Kind::KModuleAlias, 6))
            }
            "module" if self.starts_with(end, "-self") => {
                Some((Kind::KModuleSelf, 5))
            }
            _ => None,
        };
        if let Some((kind, extra)) = hyphenated {
            return (kind, len + extra);
        }

        // `foo!` and `foo=` are longer than `foo`, so they win over it and
        // over a keyword
        match self.byte(end) {
            b'!' => return (Kind::BangIdent, len + 1),
            b'=' => return (Kind::EqIdent, len + 1),
            _ => {}
        }

        if let Some(kind) = keyword(word) {
            return (kind, len);
        }

        let mut chars = word.chars();
        let first = chars.next().expect("an identifier is not empty");
        let kind = match first {
            'A'..='Z' => Kind::UIdent,
            'a'..='z' => Kind::LIdent,
            '_' => match chars.next() {
                None => Kind::ULLIdent,
                Some('a'..='z' | '0'..='9' | '_') => Kind::ULLIdent,
                Some('A'..='Z') => Kind::ULIdent,
                Some(_) => Kind::NonAsciiIdent,
            },
            _ => Kind::NonAsciiIdent,
        };
        (kind, len)
    }
}

fn keyword(word: &str) -> Option<Kind> {
    Some(match word {
        "alias" => Kind::KAlias,
        "as" => Kind::KAs,
        "attr_accessor" => Kind::KAttrAccessor,
        "attr_reader" => Kind::KAttrReader,
        "attr_writer" => Kind::KAttrWriter,
        "bool" => Kind::KBool,
        "bot" => Kind::KBot,
        "class" => Kind::KClass,
        "def" => Kind::KDef,
        "end" => Kind::KEnd,
        "extend" => Kind::KExtend,
        "false" => Kind::KFalse,
        "in" => Kind::KIn,
        "include" => Kind::KInclude,
        "instance" => Kind::KInstance,
        "interface" => Kind::KInterface,
        "module" => Kind::KModule,
        "nil" => Kind::KNil,
        "out" => Kind::KOut,
        "prepend" => Kind::KPrepend,
        "private" => Kind::KPrivate,
        "public" => Kind::KPublic,
        "return" => Kind::KReturn,
        "self" => Kind::KSelf,
        "singleton" => Kind::KSingleton,
        "skip" => Kind::KSkip,
        "__todo__" => Kind::KTodo,
        "top" => Kind::KTop,
        "true" => Kind::KTrue,
        "type" => Kind::KType,
        "unchecked" => Kind::KUnchecked,
        "untyped" => Kind::KUntyped,
        "use" => Kind::KUse,
        "void" => Kind::KVoid,
        _ => return None,
    })
}

/// ASCII letters, digits and `_`, and any other character but U+FFFD, which
/// RBS uses for a byte that is not valid
fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || (!c.is_ascii() && c != '\u{FFFD}')
}

fn is_ident_start(c: char) -> bool {
    is_ident_char(c) && !c.is_ascii_digit()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn kinds(text: &str) -> Vec<Kind> {
        let mut kinds: Vec<Kind> =
            tokenize(text).iter().map(|token| token.kind).collect();
        assert_eq!(kinds.pop(), Some(Kind::Eof));
        kinds
    }

    fn words(text: &str) -> Vec<&str> {
        let tokens = tokenize(text);
        tokens[..tokens.len() - 1]
            .iter()
            .map(|token| &text[token.start..token.end])
            .collect()
    }

    #[test]
    fn punctuation() {
        use Kind::*;
        assert_eq!(
            kinds("( ) [ ] { } , | ^ & ? * ** . ... -> => = : :: < >"),
            [
                LParen, RParen, LBracket, RBracket, LBrace, RBrace, Comma, Bar,
                Hat, Amp, Question, Star, Star2, Dot, Dot3, Arrow, FatArrow,
                Eq, Colon, Colon2, Lt, Gt
            ]
        );
    }

    #[test]
    fn brackets_that_touch_are_one_token() {
        assert_eq!(kinds("[]"), [Kind::ArefOpr]);
        assert_eq!(kinds("[ ]"), [Kind::LBracket, Kind::RBracket]);
        assert_eq!(kinds("[]="), [Kind::Operator]);
        assert_eq!(kinds("Foo[]"), [Kind::UIdent, Kind::ArefOpr]);
    }

    #[test]
    fn operators_that_are_not_tokens_of_their_own() {
        for operator in ["==", "===", "=~", "<=", "<<", "<=>", ">=", ">>", "!"]
        {
            assert_eq!(kinds(operator), [Kind::Operator], "{operator}");
        }
        assert_eq!(kinds("%"), [Kind::Operator]);
        assert_eq!(kinds("+"), [Kind::Operator]);
    }

    #[test]
    fn identifiers() {
        use Kind::*;
        assert_eq!(
            kinds("Foo foo _Foo _foo _ _1 Foo9 foo_bar"),
            [
                UIdent, LIdent, ULIdent, ULLIdent, ULLIdent, ULLIdent, UIdent,
                LIdent
            ]
        );
        assert_eq!(kinds("foo! foo= Foo!"), [BangIdent, EqIdent, BangIdent]);
        assert_eq!(kinds("@foo @@foo $foo"), [AIdent, A2Ident, GIdent]);
        assert_eq!(kinds("`foo bar`"), [QIdent]);
    }

    #[test]
    fn identifiers_with_characters_that_are_not_ascii() {
        use Kind::*;
        // RBS can't tell the case of a first character that is not ASCII, so those
        // names are tokens of their own
        assert_eq!(
            kinds("Fooé éa Éa _é"),
            [UIdent, NonAsciiIdent, NonAsciiIdent, NonAsciiIdent]
        );
        assert_eq!(words("Foo日本語::Bar"), ["Foo日本語", "::", "Bar"]);
        // U+FFFD is what RBS uses for a byte that is not valid
        assert_eq!(kinds("Foo\u{FFFD}"), [UIdent, Error]);
    }

    #[test]
    fn keywords() {
        use Kind::*;
        assert_eq!(
            kinds(
                "bool untyped void nil self instance class top bot true false"
            ),
            [
                KBool, KUntyped, KVoid, KNil, KSelf, KInstance, KClass, KTop,
                KBot, KTrue, KFalse
            ]
        );
        assert_eq!(
            kinds("singleton skip return __todo__"),
            [KSingleton, KSkip, KReturn, KTodo]
        );
        assert_eq!(
            kinds("class-alias module-alias module-self @rbs"),
            [KClassAlias, KModuleAlias, KModuleSelf, KAtRbs]
        );
    }

    #[test]
    fn keywords_are_whole_words() {
        use Kind::*;
        assert_eq!(kinds("boolean voidx selfie"), [LIdent, LIdent, LIdent]);
        assert_eq!(kinds("bool! bool="), [BangIdent, EqIdent]);
        assert_eq!(kinds("@rbsx @rbs_"), [AIdent, AIdent]);
        assert_eq!(words("class-aliasFoo"), ["class-alias", "Foo"]);
        assert_eq!(words("module-selfie"), ["module-self", "ie"]);
        assert_eq!(kinds("class-"), [KClass, Operator]);
    }

    #[test]
    fn a_name_and_a_symbol_are_not_a_keyword_argument() {
        // RBS reads `name:String` as `name` and the symbol `:String`
        use Kind::*;
        assert_eq!(kinds("name:String"), [LIdent, Symbol]);
        assert_eq!(kinds("name: String"), [LIdent, Colon, UIdent]);
        assert_eq!(kinds("name?: String"), [LIdent, Question, Colon, UIdent]);
    }

    #[test]
    fn literals() {
        use Kind::*;
        assert_eq!(
            kinds("1 -1 +1 1_000 :foo :foo? :+ :[]= :@iv :$gv"),
            [
                Integer, Integer, Integer, Integer, Symbol, Symbol, Symbol,
                Symbol, Symbol, Symbol
            ]
        );
        assert_eq!(
            kinds(r#""a" 'a' :"a" :'a'"#),
            [DqString, SqString, DqSymbol, SqSymbol]
        );
    }

    #[test]
    fn double_quoted_strings() {
        use Kind::*;
        assert_eq!(kinds(r#""a\"b""#), [DqString]);
        assert_eq!(kinds(r#""\u0041\x41\101""#), [DqString]);
        // `\u` takes four hex digits, and `\x` at least one, or it is not a
        // string
        assert_eq!(kinds(r#""\u00""#), [Error, Error, LIdent, Error]);
        assert_eq!(kinds(r#""\xZ""#), [Error, Error, LIdent, Error]);
        assert_eq!(kinds(r#""unterminated"#), [Error, LIdent]);
    }

    #[test]
    fn single_quoted_strings_are_the_longest_match() {
        use Kind::*;
        assert_eq!(kinds(r"'it\'s'"), [SqString]);
        // The `'` after the `\` can end the string, or be in it
        assert_eq!(kinds(r"'a\'"), [SqString]);
        assert_eq!(words(r"'a\' b'"), [r"'a\' b'"]);
        // But a `'` that does not come after one ends it
        assert_eq!(words(r"'a\' | 'b'"), [r"'a\' | '", "b", "'"]);
        assert_eq!(kinds("'unterminated"), [Error, LIdent]);
    }

    #[test]
    fn comments_and_whitespace_are_not_tokens() {
        assert_eq!(words("Foo # a comment\nBar"), ["Foo", "Bar"]);
        assert_eq!(words("Foo\t \r\n Bar"), ["Foo", "Bar"]);
        // `--` is a description, up to the end of the text, new lines too
        assert_eq!(
            words("Foo -- a description\n  Bar"),
            ["Foo", "-- a description\n  Bar"]
        );
        assert_eq!(kinds("Foo -- ..."), [Kind::UIdent, Kind::InlineComment]);
    }

    #[test]
    fn annotations() {
        for annotation in
            ["%a{pure}", "%a(pure)", "%a[pure]", "%a|pure|", "%a<pure>"]
        {
            assert_eq!(kinds(annotation), [Kind::Annotation], "{annotation}");
        }
        assert_eq!(
            kinds("%a{pure"),
            [Kind::Operator, Kind::LIdent, Kind::LBrace, Kind::LIdent]
        );
    }

    #[test]
    fn the_text_ends_at_a_nul() {
        assert_eq!(words("Foo\0Bar"), ["Foo"]);
        assert_eq!(kinds(""), []);
    }

    #[test]
    fn what_is_not_a_token_is_an_error() {
        assert_eq!(kinds("\u{c}"), [Kind::Error]);
        assert_eq!(kinds("; Foo"), [Kind::Error, Kind::UIdent]);
    }

    #[test]
    fn tokens_have_their_offsets() {
        let tokens = tokenize("Foo::Bar -> é");
        let offsets: Vec<(usize, usize)> = tokens
            .iter()
            .map(|token| (token.start, token.end))
            .collect();
        assert_eq!(
            offsets,
            [(0, 3), (3, 5), (5, 8), (9, 11), (12, 14), (14, 14)]
        );
    }
}
