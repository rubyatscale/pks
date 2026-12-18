// Derived from the parser of RBS (https://github.com/ruby/rbs, src/parser.c).
// Copyright (C) 2019 Soutaro Matsumoto. All rights reserved.
// Used under the 2-clause BSD license, see LICENSE-RBS.

//! A parser for the text of an inline RBS annotation, that finds the type
//! names in it. It is a port of the part of RBS 4.3's `src/parser.c` that
//! `rbs_parse_inline_leading_annotation` and
//! `rbs_parse_inline_trailing_annotation` run, with the same function names.
//!
//! It builds no AST, only the names. As in RBS, an annotation that doesn't
//! parse has none, so `#: see Foo for details` has no references.

use super::lexer::{tokenize, Kind, Token};
use std::collections::HashSet;

/// RBS has no limit on how deep types nest, but a comment must not be able to
/// overflow the stack.
const MAX_DEPTH: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NameKind {
    /// `Foo`
    Class,
    /// `_Foo`
    Interface,
    /// `foo`
    Alias,
}

/// A type name in an annotation, as `Foo`, `::Foo::Bar` or `Foo::_Bar`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TypeName {
    pub kind: NameKind,
    /// The offsets of the name in the text, `::` and namespace included
    pub start: usize,
    pub end: usize,
    /// The end of the namespace of the name, if it has constants in it:
    /// `Foo::Bar` in `Foo::Bar::baz`, but nothing in `::baz`
    pub namespace_end: Option<usize>,
}

impl TypeName {
    /// The offsets of the Ruby constant the name refers to. A class is one, and
    /// the namespace of an interface or an alias is, but the name of the
    /// interface or alias is only RBS's.
    pub(super) fn constant(&self) -> Option<(usize, usize)> {
        match self.kind {
            NameKind::Class => Some((self.start, self.end)),
            NameKind::Interface | NameKind::Alias => {
                self.namespace_end.map(|end| (self.start, end))
            }
        }
    }
}

/// The type names in the annotation that starts a comment block, of `# @rbs`
/// and `#:`, or `None` if RBS can't parse it
pub(super) fn parse_leading(text: &str) -> Option<Vec<TypeName>> {
    let mut parser = Parser::new(text);
    parser.leading_annotation()?;
    parser.advance_assert(Kind::Eof)?;
    Some(parser.names)
}

/// The type names in a trailing annotation, of `#:` and `#[`, or `None` if
/// RBS can't parse it
pub(super) fn parse_trailing(text: &str) -> Option<Vec<TypeName>> {
    let mut parser = Parser::new(text);
    parser.trailing_annotation()?;
    parser.advance_assert(Kind::Eof)?;
    Some(parser.names)
}

/// `None` where RBS has a syntax error
type Parse<T = ()> = Option<T>;

#[derive(Clone, Copy)]
struct Allowed {
    class: bool,
    interface: bool,
    alias: bool,
}

const CLASS: Allowed = Allowed {
    class: true,
    interface: false,
    alias: false,
};
const CLASS_OR_INTERFACE: Allowed = Allowed {
    class: true,
    interface: true,
    alias: false,
};
const ANY_NAME: Allowed = Allowed {
    class: true,
    interface: true,
    alias: true,
};

/// RBS's `void_allowed`, `self_allowed` and `classish_allowed`
#[derive(Clone, Copy)]
struct Context {
    void: bool,
    self_type: bool,
    classish: bool,
}

const fn context(void: bool, self_type: bool, classish: bool) -> Context {
    Context {
        void,
        self_type,
        classish,
    }
}

struct Parser<'a> {
    text: &'a str,
    tokens: Vec<Token>,
    /// The index of RBS's `next_token`, in `tokens`
    index: usize,
    /// RBS's `current_token`
    current: Token,
    /// The type variables in scope, a table for each method type being parsed
    type_variables: Vec<Vec<&'a str>>,
    names: Vec<TypeName>,
    depth: usize,
}

impl<'a> Parser<'a> {
    fn new(text: &'a str) -> Self {
        Parser {
            text,
            tokens: tokenize(text),
            index: 0,
            current: Token::NULL,
            type_variables: vec![],
            names: vec![],
            depth: 0,
        }
    }

    // RBS looks at the three tokens after the current one. At the end of the text
    // they are all its end.
    fn peek(&self, n: usize) -> Token {
        self.tokens[(self.index + n).min(self.tokens.len() - 1)]
    }

    fn next(&self) -> Kind {
        self.peek(0).kind
    }

    fn advance(&mut self) {
        self.current = self.peek(0);
        if self.index < self.tokens.len() - 1 {
            self.index += 1;
        }
    }

    fn advance_assert(&mut self, kind: Kind) -> Parse {
        self.advance();
        (self.current.kind == kind).then_some(())
    }

    fn advance_if(&mut self, kind: Kind) -> bool {
        let matches = self.next() == kind;
        if matches {
            self.advance();
        }
        matches
    }

    fn is_type_variable(&self, name: &str) -> bool {
        self.type_variables
            .iter()
            .any(|table| table.contains(&name))
    }

    /// The tokens of a name touch each other: there are no gaps.
    fn parse_type_name(&mut self, allowed: Allowed) -> Parse {
        let start = self.current.start;

        if self.current.kind == Kind::Colon2 {
            if self.current.end != self.peek(0).start {
                return None;
            }
            self.advance();
        }

        let mut namespace_end = None;
        while self.current.kind == Kind::UIdent
            && self.next() == Kind::Colon2
            && self.current.end == self.peek(0).start
            && self.peek(0).end == self.peek(1).start
        {
            namespace_end = Some(self.current.end);
            self.advance();
            self.advance();
        }

        let kind = match self.current.kind {
            Kind::LIdent | Kind::KSkip | Kind::KReturn if allowed.alias => {
                NameKind::Alias
            }
            Kind::ULIdent if allowed.interface => NameKind::Interface,
            Kind::UIdent if allowed.class => NameKind::Class,
            _ => return None,
        };
        self.names.push(TypeName {
            kind,
            start,
            end: self.current.end,
            namespace_end,
        });
        Some(())
    }

    fn parse_type_list(&mut self, eol: Kind, context: Context) -> Parse {
        loop {
            self.parse_type(context)?;

            if self.next() == Kind::Comma {
                self.advance();
                if self.next() == eol {
                    return Some(());
                }
            } else if self.next() == eol {
                return Some(());
            } else {
                return None;
            }
        }
    }

    /// As `parse_type_list`, but a `]` can't come after a comma
    fn parse_type_list_with_commas(
        &mut self,
        eol: Kind,
        context: Context,
    ) -> Parse {
        loop {
            self.parse_type(context)?;

            if self.next() == Kind::Comma {
                self.advance();
                if self.next() == eol {
                    if eol == Kind::RBracket {
                        return None;
                    }
                    return Some(());
                }
            } else if self.next() == eol {
                return Some(());
            } else {
                return None;
            }
        }
    }

    fn parse_function_param(&mut self, context: Context) -> Parse {
        self.parse_type(Context {
            void: false,
            ..context
        })?;

        if matches!(self.next(), Kind::Comma | Kind::RParen) {
            return Some(());
        }
        self.advance();
        self.current.kind.is_keyword_token().then_some(())
    }

    fn parse_keyword_key(&mut self) -> Parse<&'a str> {
        self.advance();
        let start = self.current.start;
        let mut end = self.current.end;
        if self.next() == Kind::Question {
            end = self.peek(0).end;
            self.advance();
        }
        Some(&self.text[start..end])
    }

    fn parse_keyword(
        &mut self,
        memo: &mut HashSet<&'a str>,
        context: Context,
    ) -> Parse {
        let key = self.parse_keyword_key()?;
        if !memo.insert(key) {
            // A duplicated keyword argument
            return None;
        }
        self.advance_assert(Kind::Colon)?;
        self.parse_function_param(context)
    }

    fn is_keyword(&self) -> bool {
        let (next, next2, next3) = (self.peek(0), self.peek(1), self.peek(2));
        if !next.kind.is_keyword_token() {
            return false;
        }
        (next2.kind == Kind::Colon && next.end == next2.start)
            || (next2.kind == Kind::Question
                && next3.kind == Kind::Colon
                && next.end == next2.start
                && next2.end == next3.start)
    }

    /// Whether the parameters are `(?)`, which are untyped.
    ///
    /// The `...` of a forwarding parameter is syntax that RBS does not enable
    /// where it reads annotations in Ruby code.
    fn parse_params(&mut self, context: Context) -> Parse<bool> {
        enum Phase {
            Required,
            Optional,
            Rest,
            Trailing,
            Keywords,
            End,
        }

        if self.next() == Kind::Question && self.peek(1).kind == Kind::RParen {
            self.advance();
            return Some(true);
        }
        if self.next() == Kind::RParen {
            return Some(false);
        }

        let mut memo = HashSet::new();
        let mut phase = Phase::Required;
        loop {
            match phase {
                Phase::Required => loop {
                    match self.next() {
                        Kind::Question => {
                            phase = Phase::Optional;
                            break;
                        }
                        Kind::Star => {
                            phase = Phase::Rest;
                            break;
                        }
                        Kind::Star2 => {
                            phase = Phase::Keywords;
                            break;
                        }
                        Kind::RParen => {
                            phase = Phase::End;
                            break;
                        }
                        Kind::Dot3 => return None,
                        _ => {
                            if self.is_keyword() {
                                phase = Phase::Keywords;
                                break;
                            }
                            self.parse_function_param(context)?;
                        }
                    }
                    if !self.advance_if(Kind::Comma) {
                        phase = Phase::End;
                        break;
                    }
                },
                Phase::Optional => loop {
                    if self.next() != Kind::Question {
                        phase = Phase::Rest;
                        break;
                    }
                    self.advance();
                    if self.is_keyword() {
                        self.parse_keyword(&mut memo, context)?;
                        self.advance_if(Kind::Comma);
                        phase = Phase::Keywords;
                        break;
                    }
                    self.parse_function_param(context)?;
                    if !self.advance_if(Kind::Comma) {
                        phase = Phase::End;
                        break;
                    }
                },
                Phase::Rest => {
                    phase = Phase::Trailing;
                    if self.next() == Kind::Star {
                        self.advance();
                        self.parse_function_param(context)?;
                        if !self.advance_if(Kind::Comma) {
                            phase = Phase::End;
                        }
                    }
                }
                Phase::Trailing => loop {
                    match self.next() {
                        Kind::Question | Kind::Star2 => {
                            phase = Phase::Keywords;
                            break;
                        }
                        Kind::Star | Kind::RParen => {
                            phase = Phase::End;
                            break;
                        }
                        _ => {
                            if self.is_keyword() {
                                phase = Phase::Keywords;
                                break;
                            }
                            self.parse_function_param(context)?;
                        }
                    }
                    if !self.advance_if(Kind::Comma) {
                        phase = Phase::End;
                        break;
                    }
                },
                Phase::Keywords => loop {
                    match self.next() {
                        Kind::Question => {
                            self.advance();
                            if !self.is_keyword() {
                                return None;
                            }
                            self.parse_keyword(&mut memo, context)?;
                        }
                        Kind::Star2 => {
                            self.advance();
                            self.parse_function_param(context)?;
                        }
                        kind if kind.is_keyword_token() => {
                            if !self.is_keyword() {
                                return None;
                            }
                            self.parse_keyword(&mut memo, context)?;
                        }
                        _ => {
                            phase = Phase::End;
                            break;
                        }
                    }
                    if !self.advance_if(Kind::Comma) {
                        phase = Phase::End;
                        break;
                    }
                },
                Phase::End => {
                    return (self.next() == Kind::RParen).then_some(false);
                }
            }
        }
    }

    fn parse_optional(&mut self, context: Context) -> Parse<bool> {
        let is_void = self.parse_simple(context)?;

        if self.next() == Kind::Question {
            if context.void && is_void {
                return None;
            }
            self.advance();
            return Some(false);
        }
        Some(is_void)
    }

    fn parse_self_type_binding(&mut self, context: Context) -> Parse {
        if self.next() == Kind::LBracket {
            self.advance();
            self.advance_assert(Kind::KSelf)?;
            self.advance_assert(Kind::Colon)?;
            self.parse_type(Context {
                void: false,
                ..context
            })?;
            self.advance_assert(Kind::RBracket)?;
        }
        Some(())
    }

    fn parse_function(
        &mut self,
        accept_type_binding: bool,
        block_allowed: bool,
        context: Context,
    ) -> Parse {
        let mut untyped_params = false;
        if self.next() == Kind::LParen {
            self.advance();
            untyped_params = self.parse_params(context)?;
            self.advance_assert(Kind::RParen)?;
        }

        // A method type does not take a self type binding
        if accept_type_binding {
            self.parse_self_type_binding(context)?;
        } else if untyped_params && self.next() != Kind::Arrow {
            return None;
        }

        let optional_block =
            self.next() == Kind::Question && self.peek(1).kind == Kind::LBrace;
        let has_block = self.next() == Kind::LBrace || optional_block;
        if !block_allowed && has_block {
            return None;
        }
        if optional_block {
            self.advance();
        }

        if self.next() == Kind::LBrace {
            self.advance();

            if self.next() == Kind::LParen {
                self.advance();
                self.parse_params(Context {
                    void: false,
                    ..context
                })?;
                self.advance_assert(Kind::RParen)?;
            }
            self.parse_self_type_binding(context)?;

            self.advance_assert(Kind::Arrow)?;
            self.parse_optional(Context {
                void: true,
                ..context
            })?;
            self.advance_assert(Kind::RBrace)?;
        }

        self.advance_assert(Kind::Arrow)?;
        self.parse_optional(Context {
            void: true,
            ..context
        })?;
        Some(())
    }

    fn parse_record_attributes(&mut self, context: Context) -> Parse {
        if self.next() == Kind::RBrace {
            return Some(());
        }

        let mut keys = HashSet::new();
        loop {
            if self.next() == Kind::Question {
                self.advance();
            }

            if self.is_keyword() {
                let key = self.parse_keyword_key()?;
                if !keys.insert(("symbol", key.to_owned())) {
                    // A duplicated record key
                    return None;
                }
                self.advance_assert(Kind::Colon)?;
            } else {
                match self.next() {
                    Kind::Symbol
                    | Kind::SqSymbol
                    | Kind::DqSymbol
                    | Kind::SqString
                    | Kind::DqString
                    | Kind::Integer
                    | Kind::KTrue
                    | Kind::KFalse => {
                        self.parse_simple(Context {
                            void: false,
                            ..context
                        })?;
                    }
                    _ => return None,
                }
                if !keys.insert(self.literal_key()) {
                    return None;
                }
                self.advance_assert(Kind::FatArrow)?;
            }

            self.parse_type(Context {
                void: false,
                ..context
            })?;

            if !self.advance_if(Kind::Comma) || self.next() == Kind::RBrace {
                return Some(());
            }
        }
    }

    /// The key of a record that is the literal that was the current token.
    ///
    /// RBS compares keys by what they are: `foo:` and `:foo` are the same, as
    /// are `'a'` and `"a"`, but not `1` and `01`. Strings are not unescaped, so
    /// the same string spelled with different escapes is two keys here.
    fn literal_key(&self) -> (&'static str, String) {
        let token = self.current;
        let text = &self.text[token.start..token.end];
        match token.kind {
            Kind::Symbol => ("symbol", text[1..].to_owned()),
            Kind::DqSymbol | Kind::SqSymbol => {
                ("symbol", text[2..text.len() - 1].to_owned())
            }
            Kind::DqString | Kind::SqString => {
                ("string", text[1..text.len() - 1].to_owned())
            }
            Kind::Integer => ("integer", text.to_owned()),
            _ => ("boolean", text.to_owned()),
        }
    }

    fn parse_instance_type(&mut self) -> Parse {
        self.parse_type_name(ANY_NAME)?;

        if self.next() == Kind::LBracket {
            self.advance();
            self.parse_type_list(Kind::RBracket, context(true, true, true))?;
            self.advance_assert(Kind::RBracket)?;
        }
        Some(())
    }

    fn parse_singleton_type(&mut self, context: Context) -> Parse {
        self.advance_assert(Kind::LParen)?;
        self.advance();
        self.parse_type_name(CLASS)?;
        self.advance_assert(Kind::RParen)?;

        if self.next() == Kind::LBracket {
            self.advance();
            self.parse_type_list(
                Kind::RBracket,
                Context {
                    void: true,
                    ..context
                },
            )?;
            self.advance_assert(Kind::RBracket)?;
        }
        Some(())
    }

    /// Whether the type is `void`
    fn parse_simple(&mut self, context: Context) -> Parse<bool> {
        // Every type with types in it, as `[Foo]` and `^() -> Foo`, goes through here
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return None;
        }
        let result = self.parse_simple_type(context);
        self.depth -= 1;
        result
    }

    fn parse_simple_type(&mut self, context: Context) -> Parse<bool> {
        self.advance();

        match self.current.kind {
            Kind::LParen => {
                let is_void = self.parse_type(context)?;
                self.advance_assert(Kind::RParen)?;
                return Some(is_void);
            }
            Kind::KClass | Kind::KInstance if !context.classish => return None,
            Kind::KSelf if !context.self_type => return None,
            Kind::KVoid => return context.void.then_some(true),
            Kind::KBool
            | Kind::KBot
            | Kind::KClass
            | Kind::KInstance
            | Kind::KNil
            | Kind::KSelf
            | Kind::KTop
            | Kind::KUntyped
            | Kind::KTodo
            | Kind::Integer
            | Kind::KTrue
            | Kind::KFalse
            | Kind::SqString
            | Kind::DqString
            | Kind::Symbol
            | Kind::SqSymbol
            | Kind::DqSymbol
            | Kind::ArefOpr => {}
            Kind::UIdent
                if self.is_type_variable(
                    &self.text[self.current.start..self.current.end],
                ) => {}
            Kind::UIdent
            | Kind::ULIdent
            | Kind::LIdent
            | Kind::KSkip
            | Kind::KReturn
            | Kind::Colon2 => self.parse_instance_type()?,
            Kind::KSingleton => self.parse_singleton_type(context)?,
            Kind::LBracket => {
                if self.next() != Kind::RBracket {
                    self.parse_type_list(
                        Kind::RBracket,
                        Context {
                            void: false,
                            ..context
                        },
                    )?;
                }
                self.advance_assert(Kind::RBracket)?;
            }
            Kind::LBrace => {
                self.parse_record_attributes(context)?;
                self.advance_assert(Kind::RBrace)?;
            }
            Kind::Hat => self.parse_function(true, true, context)?,
            _ => return None,
        }
        Some(false)
    }

    /// Whether the type is `void`
    fn parse_intersection(&mut self, context: Context) -> Parse<bool> {
        let first_is_void = self.parse_optional(context)?;

        let mut operands = 1;
        while self.next() == Kind::Amp {
            if context.void && first_is_void {
                return None;
            }
            self.advance();
            self.parse_optional(Context {
                void: false,
                ..context
            })?;
            operands += 1;
        }
        Some(first_is_void && operands == 1)
    }

    /// Whether the type is `void`
    fn parse_type(&mut self, context: Context) -> Parse<bool> {
        let first_is_void = self.parse_intersection(context)?;

        let mut operands = 1;
        while self.next() == Kind::Bar {
            if context.void && first_is_void {
                return None;
            }
            self.advance();
            self.parse_intersection(Context {
                void: false,
                ..context
            })?;
            operands += 1;
        }
        Some(first_is_void && operands == 1)
    }

    /// For a method type, where a parameter has no variance, nor a default.
    fn parse_type_params(&mut self) -> Parse {
        if self.next() == Kind::ArefOpr
            || (self.next() == Kind::LBracket
                && self.peek(1).kind == Kind::RBracket)
        {
            return None;
        }
        if self.next() != Kind::LBracket {
            return Some(());
        }
        self.advance();

        let names_before = self.names.len();
        let mut declared = vec![];
        loop {
            self.advance_assert(Kind::UIdent)?;
            let name = &self.text[self.current.start..self.current.end];
            declared.push(name);
            self.type_variables
                .last_mut()
                .expect("a method type has a table of type variables")
                .push(name);

            let (mut upper_bound, mut lower_bound) = (false, false);
            for _ in 0..2 {
                let bound = match self.next() {
                    Kind::Lt => &mut upper_bound,
                    Kind::Gt => &mut lower_bound,
                    _ => continue,
                };
                if *bound {
                    return None;
                }
                *bound = true;
                self.advance();
                self.parse_type(context(false, false, false))?;
            }

            if self.next() == Kind::Comma {
                self.advance();
            } else if self.next() == Kind::RBracket {
                break;
            } else {
                return None;
            }
        }
        self.advance_assert(Kind::RBracket)?;

        // A bound can name a parameter that comes after it, as `[A < Array[B], B]`.
        // The parser took `B` for a class, and RBS fixes it once it has read them all.
        let text = self.text;
        let mut index = 0;
        self.names.retain(|name| {
            index += 1;
            index <= names_before
                || name.kind != NameKind::Class
                || !declared.contains(&&text[name.start..name.end])
        });
        Some(())
    }

    fn parse_method_type(&mut self) -> Parse {
        self.type_variables.push(vec![]);
        self.parse_type_params()?;
        self.parse_function(false, true, context(false, true, true))?;
        self.type_variables.pop();
        Some(())
    }

    fn parse_method_overload(&mut self) -> Parse {
        // `%a{pure}` and the like
        while self.next() == Kind::Annotation {
            self.advance();
        }
        self.parse_method_type()
    }

    fn parse_inline_method_overloads(&mut self) -> Parse {
        loop {
            self.parse_method_overload()?;

            if self.next() != Kind::Bar {
                return Some(());
            }
            self.advance();
            if self.next() == Kind::Dot3 {
                self.advance();
                return Some(());
            }
        }
    }

    /// The `-- description` that can end an annotation
    fn parse_inline_comment(&mut self) {
        self.advance_if(Kind::InlineComment);
    }

    /// `@rbs name: Type`, with the `@rbs` read, and the name next
    fn parse_inline_param_type_annotation(&mut self) -> Parse {
        self.advance();
        self.advance_assert(Kind::Colon)?;
        self.parse_type(context(false, true, true))?;
        self.parse_inline_comment();
        Some(())
    }

    /// `@rbs *name: Type` and `@rbs **name: Type`, with the `@rbs` read, and
    /// the star next. The name is optional.
    fn parse_inline_splat_param_type_annotation(&mut self) -> Parse {
        self.advance();
        if matches!(self.next(), Kind::LIdent | Kind::NonAsciiIdent) {
            self.advance();
        }
        self.advance_assert(Kind::Colon)?;
        self.parse_type(context(false, true, true))?;
        self.parse_inline_comment();
        Some(())
    }

    /// `@rbs &block: ? () -> void`, with the `@rbs` read, and `&` next
    fn parse_inline_block_param_type_annotation(&mut self) -> Parse {
        self.advance();
        if matches!(self.next(), Kind::LIdent | Kind::NonAsciiIdent) {
            self.advance();
        }
        self.advance_assert(Kind::Colon)?;
        self.advance_if(Kind::Question);
        self.parse_function(true, false, context(false, true, true))?;
        self.parse_inline_comment();
        Some(())
    }

    /// `@rbs module-self: Name[Args]`, with the `@rbs` read
    fn parse_inline_module_self_annotation(&mut self) -> Parse {
        self.advance();
        self.advance_assert(Kind::Colon)?;
        self.advance();
        self.parse_type_name(CLASS_OR_INTERFACE)?;

        if self.next() == Kind::LBracket {
            self.advance();
            self.parse_type_list_with_commas(
                Kind::RBracket,
                context(true, false, false),
            )?;
            self.advance();
        }
        self.parse_inline_comment();
        Some(())
    }

    /// The annotation of a leading comment, `#: (Foo) -> Bar` or
    /// `# @rbs ...`
    fn leading_annotation(&mut self) -> Parse {
        match self.next() {
            Kind::Colon => {
                self.advance();
                self.parse_method_overload()
            }
            Kind::KAtRbs => {
                self.advance();
                match self.next() {
                    Kind::Dot3 => {
                        self.advance();
                        Some(())
                    }
                    Kind::LParen
                    | Kind::LBracket
                    | Kind::LBrace
                    | Kind::Annotation => self.parse_inline_method_overloads(),
                    // `skip` is a parameter's name if a `:` follows
                    Kind::KSkip if self.peek(1).kind != Kind::Colon => {
                        self.advance();
                        self.parse_inline_comment();
                        Some(())
                    }
                    Kind::KReturn => {
                        self.advance();
                        self.advance_assert(Kind::Colon)?;
                        self.parse_type(context(true, true, true))?;
                        self.parse_inline_comment();
                        Some(())
                    }
                    Kind::AIdent => self.parse_inline_param_type_annotation(),
                    Kind::LIdent | Kind::NonAsciiIdent | Kind::KSkip => {
                        self.parse_inline_param_type_annotation()
                    }
                    kind if kind.is_param_name_keyword() => {
                        self.parse_inline_param_type_annotation()
                    }
                    Kind::Star | Kind::Star2 => {
                        self.parse_inline_splat_param_type_annotation()
                    }
                    Kind::Amp => {
                        self.parse_inline_block_param_type_annotation()
                    }
                    Kind::KModuleSelf => {
                        self.parse_inline_module_self_annotation()
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// The annotation of a trailing comment, `#: Foo`, `#: class-alias Foo`
    /// or `#[Foo]`
    fn trailing_annotation(&mut self) -> Parse {
        match self.next() {
            Kind::Colon => {
                self.advance();
                if matches!(self.next(), Kind::KClassAlias | Kind::KModuleAlias)
                {
                    self.advance();
                    if matches!(self.next(), Kind::UIdent | Kind::Colon2) {
                        self.advance();
                        self.parse_type_name(CLASS)?;
                    }
                    return Some(());
                }
                self.parse_type(context(true, true, true))?;
                Some(())
            }
            Kind::LBracket => {
                self.advance();
                if self.next() == Kind::RBracket {
                    // A type application can't be empty
                    return None;
                }
                self.parse_type_list_with_commas(
                    Kind::RBracket,
                    context(true, true, false),
                )?;
                self.advance();
                Some(())
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    /// The constants in the annotation, or `None` if RBS can't parse it
    fn constants(
        text: &str,
        names: Option<Vec<TypeName>>,
    ) -> Option<Vec<&str>> {
        names.map(|names| {
            names
                .iter()
                .filter_map(TypeName::constant)
                .map(|(start, end)| &text[start..end])
                .collect()
        })
    }

    #[track_caller]
    fn assert_leading(text: &str, expected: &[&str]) {
        assert_eq!(
            constants(text, parse_leading(text)).as_deref(),
            Some(expected),
            "{text}"
        );
    }

    #[track_caller]
    fn assert_trailing(text: &str, expected: &[&str]) {
        assert_eq!(
            constants(text, parse_trailing(text)).as_deref(),
            Some(expected),
            "{text}"
        );
    }

    #[track_caller]
    fn assert_leading_rejected(text: &str) {
        assert_eq!(constants(text, parse_leading(text)), None, "{text}");
    }

    #[track_caller]
    fn assert_trailing_rejected(text: &str) {
        assert_eq!(constants(text, parse_trailing(text)), None, "{text}");
    }

    #[test]
    fn a_method_type_after_a_colon() {
        assert_leading(
            ": (Integer, Foo::Bar) -> ::Baz",
            &["Integer", "Foo::Bar", "::Baz"],
        );
        assert_leading(": () -> void", &[]);
    }

    #[test]
    fn a_method_type_after_at_rbs() {
        assert_leading(
            "@rbs (Integer, Integer) -> Integer",
            &["Integer", "Integer", "Integer"],
        );
    }

    #[test]
    fn overloads_of_a_method_type() {
        assert_leading(
            "@rbs (Integer, Integer) -> Integer\n   | (Float, Float) -> Float",
            &["Integer", "Integer", "Integer", "Float", "Float", "Float"],
        );
    }

    #[test]
    fn colon_takes_one_method_type() {
        assert_leading_rejected(": (Foo) -> Bar | (Baz) -> Qux");
    }

    #[test]
    fn overloads_that_end_in_dots_extend_the_ones_of_the_super_method() {
        assert_leading(
            "@rbs (Float, Float) -> Float | ...",
            &["Float", "Float", "Float"],
        );
        assert_leading("@rbs ...", &[]);
        assert_leading_rejected("@rbs ... | (Foo) -> Bar");
    }

    #[test]
    fn kinds_of_parameters() {
        assert_leading(
            "@rbs (A, ?B, *C, D, e: E, ?f: F, **G) -> H",
            &["A", "B", "C", "D", "E", "F", "G", "H"],
        );
    }

    #[test]
    fn parameters_can_have_names() {
        assert_leading(
            "@rbs (Foo foo, ?Bar bar, *Baz baz, key: Qux key, **Zap opts) -> Zip",
            &["Foo", "Bar", "Baz", "Qux", "Zap", "Zip"],
        );
        // Any identifier, a keyword too, can be a name
        assert_leading(
            "@rbs (Foo class, Bar end) -> Baz",
            &["Foo", "Bar", "Baz"],
        );
    }

    #[test]
    fn a_keyword_argument_cant_be_given_twice() {
        assert_leading_rejected("@rbs (a: Foo, a: Bar) -> Baz");
        assert_leading_rejected("@rbs (a: Foo, ?a: Bar) -> Baz");
        assert_leading("@rbs (a: Foo, b: Bar) -> Baz", &["Foo", "Bar", "Baz"]);
    }

    #[test]
    fn untyped_parameters() {
        assert_leading("@rbs (?) -> Foo", &["Foo"]);
        // A method type with them can't have a block, nor a self binding
        assert_leading_rejected("@rbs (?) { (Foo) -> Bar } -> Baz");
        assert_leading_rejected("@rbs (?) [self: Foo] -> Bar");
        // But a proc, and the block of a method type, can
        assert_trailing(
            ": ^(?) { (Foo) -> Bar } -> Baz",
            &["Foo", "Bar", "Baz"],
        );
        assert_leading("@rbs () { (?) -> Foo } -> Bar", &["Foo", "Bar"]);
    }

    #[test]
    fn forwarding_parameters_are_not_syntax_in_annotations() {
        assert_leading_rejected("@rbs (...) -> Foo");
        assert_leading_rejected("@rbs (Foo, ...) -> Bar");
    }

    #[test]
    fn blocks() {
        assert_leading(
            "@rbs (Foo) { (Bar) -> Baz } -> Qux",
            &["Foo", "Bar", "Baz", "Qux"],
        );
        assert_leading(
            "@rbs (Foo) ?{ (Bar) -> Baz } -> Qux",
            &["Foo", "Bar", "Baz", "Qux"],
        );
        assert_leading(
            "@rbs { () [self: Foo] -> Bar } -> Baz",
            &["Foo", "Bar", "Baz"],
        );
    }

    #[test]
    fn method_types_have_no_self_binding_but_blocks_do() {
        assert_leading_rejected("@rbs () [self: Foo] -> Bar");
        assert_leading(
            "@rbs () { [self: Foo] -> Bar } -> Baz",
            &["Foo", "Bar", "Baz"],
        );
    }

    #[test]
    fn annotations_of_a_method_type() {
        assert_leading(": %a{pure} %a(foo bar) (Foo) -> Bar", &["Foo", "Bar"]);
        assert_leading(
            "@rbs %a{pure} (Foo) -> Bar | %a{impure} (Baz) -> Qux",
            &["Foo", "Bar", "Baz", "Qux"],
        );
    }

    #[test]
    fn type_variables_are_not_constants() {
        assert_leading("@rbs [T] (T) -> T", &[]);
        assert_leading(
            "@rbs [T, U] (T, Array[U]) -> Hash[T, Foo]",
            &["Array", "Hash", "Foo"],
        );
    }

    #[test]
    fn type_variables_are_in_the_method_type_that_declares_them() {
        // In the second overload `T` is a constant
        assert_leading("@rbs [T] (T) -> T | (T) -> T", &["T", "T"]);
        // And before it declares any, in the types of the other
        assert_leading("@rbs (T) -> Foo | [T] (T) -> T", &["T", "Foo"]);
    }

    #[test]
    fn the_bounds_of_type_variables_are_types() {
        assert_leading("@rbs [T < Numeric] (T) -> T", &["Numeric"]);
        assert_leading(
            "@rbs [T < Numeric, U > Foo] (T, U) -> T",
            &["Numeric", "Foo"],
        );
        assert_leading(
            "@rbs [T < Numeric > Foo] (T) -> T",
            &["Numeric", "Foo"],
        );
        assert_leading_rejected("@rbs [T < Numeric < Foo] (T) -> T");
    }

    #[test]
    fn a_bound_can_have_a_type_variable_that_comes_after() {
        assert_leading("@rbs [A < Array[B], B] (A) -> B", &["Array"]);
        // But it is one only if it is `B`, and not `::B` or `Foo::B`
        assert_leading("@rbs [A < Array[::B], B] (A) -> B", &["Array", "::B"]);
        assert_leading(
            "@rbs [A < Array[Foo::B], B] (A) -> B",
            &["Array", "Foo::B"],
        );
    }

    #[test]
    fn a_type_variable_that_is_not_in_brackets_is_a_class() {
        assert_leading("@rbs (T) -> T", &["T", "T"]);
        assert_leading_rejected("@rbs [t] (t) -> t");
    }

    #[test]
    fn a_method_type_with_nothing_in_brackets_or_a_variance_isnt_one() {
        assert_leading_rejected("@rbs [] (T) -> T");
        assert_leading_rejected("@rbs [in T] (T) -> T");
        assert_leading_rejected("@rbs [T = Foo] (T) -> T");
        assert_leading_rejected("@rbs [T,] (T) -> T");
    }

    #[test]
    fn names_of_classes() {
        assert_trailing(": Foo", &["Foo"]);
        assert_trailing(": Foo::Bar::Baz", &["Foo::Bar::Baz"]);
        assert_trailing(": ::Foo", &["::Foo"]);
        assert_trailing(": ::Foo::Bar", &["::Foo::Bar"]);
    }

    #[test]
    fn the_namespaces_of_interfaces_and_aliases_are_constants_and_their_names_arent(
    ) {
        assert_trailing(": _Each[Foo]", &["Foo"]);
        assert_trailing(": Foo::_Each[Bar]", &["Foo", "Bar"]);
        assert_trailing(": ::Foo::Bar::_Each", &["::Foo::Bar"]);
        assert_trailing(": name", &[]);
        assert_trailing(": Foo::name", &["Foo"]);
        assert_trailing(": ::Foo::name[Bar]", &["::Foo", "Bar"]);
        // `::name` and `::_Each` are in the root, which isn't a constant
        assert_trailing(": ::name", &[]);
        assert_trailing(": ::_Each", &[]);
    }

    #[test]
    fn the_parts_of_a_name_touch_each_other() {
        assert_trailing_rejected(": Foo :: Bar");
        assert_trailing_rejected(": Foo:: Bar");
        assert_trailing_rejected(": Foo ::Bar");
        assert_trailing_rejected(": :: Foo");
        assert_trailing_rejected(": Foo::");
        assert_trailing_rejected(": ::");
    }

    #[test]
    fn built_in_types_and_literals_are_not_constants() {
        assert_trailing(
            ": bool | nil | untyped | top | bot | self | instance | class | __todo__",
            &[],
        );
        assert_trailing(": true | false | 1 | -1 | +2 | 1_000", &[]);
        assert_trailing(
            r#": "str" | 'str' | :sym | :"quoted" | :'quoted' | :foo? | :+ | :[]"#,
            &[],
        );
    }

    #[test]
    fn composite_types() {
        assert_trailing(": Foo | Bar & Baz?", &["Foo", "Bar", "Baz"]);
        assert_trailing(": (Foo | Bar)?", &["Foo", "Bar"]);
        assert_trailing(": [Foo, Bar]", &["Foo", "Bar"]);
        assert_trailing(": [Foo, Bar,]", &["Foo", "Bar"]);
        assert_trailing(": []", &[]);
        assert_trailing(
            ": Hash[Foo, Array[Bar]]",
            &["Hash", "Foo", "Array", "Bar"],
        );
        assert_trailing(": Array[Foo,]", &["Array", "Foo"]);
    }

    #[test]
    fn records() {
        assert_trailing(
            ": { name: String, version: Integer }",
            &["String", "Integer"],
        );
        assert_trailing(": { ?name: String, id: Foo }", &["String", "Foo"]);
        assert_trailing(
            r#": { 1 => Foo, "a" => Bar, :b => Baz, true => Qux }"#,
            &["Foo", "Bar", "Baz", "Qux"],
        );
        assert_trailing(": {}", &[]);
    }

    #[test]
    fn a_record_cant_have_a_key_twice() {
        assert_trailing_rejected(": { a: Foo, a: Bar }");
        assert_trailing_rejected(": { a: Foo, :a => Bar }");
        assert_trailing_rejected(r#": { "a" => Foo, 'a' => Bar }"#);
        assert_trailing_rejected(": { 1 => Foo, 1 => Bar }");
        assert_trailing_rejected(": { true => Foo, true => Bar }");
        // These are different keys
        assert_trailing(": { a: Foo, a?: Bar }", &["Foo", "Bar"]);
        assert_trailing(r#": { a: Foo, "a" => Bar }"#, &["Foo", "Bar"]);
        assert_trailing(": { 1 => Foo, 01 => Bar }", &["Foo", "Bar"]);
    }

    #[test]
    fn procs() {
        assert_trailing(": ^(Foo) -> Bar", &["Foo", "Bar"]);
        assert_trailing(": ^() -> void", &[]);
        assert_trailing(": ^(?) -> Foo", &["Foo"]);
        assert_trailing(": ^-> Foo", &["Foo"]);
        assert_trailing(
            ": ^(Foo) { (Bar) -> Baz } -> Qux",
            &["Foo", "Bar", "Baz", "Qux"],
        );
        assert_trailing(": ^(Foo) [self: Bar] -> Baz", &["Foo", "Bar", "Baz"]);
    }

    #[test]
    fn singleton_types() {
        assert_trailing(": singleton(Foo)", &["Foo"]);
        assert_trailing(": singleton(::Foo::Bar)", &["::Foo::Bar"]);
        assert_trailing(": singleton(Foo)[Bar]", &["Foo", "Bar"]);
        assert_trailing_rejected(": singleton(_Foo)");
        assert_trailing_rejected(": singleton(foo)");
        assert_trailing_rejected(": singleton Foo");
    }

    #[test]
    fn where_void_self_and_class_are_allowed() {
        assert_trailing(": void", &[]);
        assert_trailing_rejected(": void?");
        assert_trailing_rejected(": void | Foo");
        assert_trailing_rejected(": void & Foo");
        // Only where a type is the whole of it, or the result of a function
        assert_trailing_rejected(": Foo | void");
        assert_trailing_rejected(": [void]");
        assert_trailing(": ^() -> void", &[]);
        assert_leading("@rbs (Foo) -> void", &["Foo"]);
        assert_leading_rejected("@rbs (void) -> Foo");
        assert_leading_rejected("@rbs x: void");
        assert_leading("@rbs return: void", &[]);
        assert_leading("@rbs x: self | instance | class", &[]);
        assert_leading_rejected("@rbs module-self: Foo[self]");
        assert_leading_rejected("@rbs module-self: Foo[class]");
        assert_leading("@rbs module-self: Foo[void]", &["Foo"]);
        assert_leading_rejected("@rbs [T < self] (T) -> T");
    }

    #[test]
    fn a_type_that_nests_deeply_is_not_read() {
        let deep = |open: &str, close: &str| {
            format!(": {}Foo{}", open.repeat(10_000), close.repeat(10_000))
        };
        assert_trailing_rejected(&deep("[", "]"));
        assert_trailing_rejected(&deep("(", ")"));
        assert_trailing_rejected(&deep("^->", ""));
        assert_trailing_rejected(&deep("Array[", "]"));
        assert_trailing_rejected(&deep("{ a: ", " }"));
    }

    #[test]
    fn a_parameter() {
        assert_leading("@rbs x: Integer", &["Integer"]);
        assert_leading(
            "@rbs x: Integer -- required positional argument",
            &["Integer"],
        );
        // The description goes up to the end
        assert_leading(
            "@rbs x: Integer --\n  Foo is a description\n  Bar",
            &["Integer"],
        );
        // Any identifier, a keyword too, can be a name
        assert_leading("@rbs class: Foo", &["Foo"]);
        assert_leading("@rbs end: Foo", &["Foo"]);
        assert_leading("@rbs skip: Foo", &["Foo"]);
    }

    #[test]
    fn a_name_needs_to_be_followed_by_a_colon_and_a_space() {
        assert_leading_rejected("@rbs x Integer");
        assert_leading_rejected("@rbs x:Integer");
        assert_leading_rejected("@rbs Foo: Integer");
    }

    #[test]
    fn the_result() {
        assert_leading(
            "@rbs return: String -- a human-readable representation",
            &["String"],
        );
        assert_leading("@rbs return: void", &[]);
        assert_leading_rejected("@rbs return String");
    }

    #[test]
    fn splat_parameters() {
        assert_leading("@rbs *a: String -- an array", &["String"]);
        assert_leading("@rbs **b: Foo", &["Foo"]);
        assert_leading("@rbs *: String", &["String"]);
        assert_leading("@rbs **: Foo", &["Foo"]);
        assert_leading_rejected("@rbs *A: Foo");
    }

    #[test]
    fn block_parameters() {
        assert_leading("@rbs &block: () -> void", &[]);
        assert_leading("@rbs &block: (Foo) -> Bar", &["Foo", "Bar"]);
        assert_leading("@rbs &: (Foo) -> Bar", &["Foo", "Bar"]);
        assert_leading("@rbs &block: ? (Foo) -> Bar", &["Foo", "Bar"]);
        assert_leading(
            "@rbs &block: (Foo) -> Bar -- the block",
            &["Foo", "Bar"],
        );
        assert_leading_rejected("@rbs &block: Foo");
        // They aren't method types, so they have no block of their own
        assert_leading_rejected("@rbs &block: () { () -> void } -> void");
    }

    #[test]
    fn the_self_type_of_a_block_parameter_is_a_constant() {
        // RBS reads it, but leaves it out of what it makes of the annotation
        assert_leading("@rbs &block: () [self: Foo] -> Bar", &["Foo", "Bar"]);
    }

    #[test]
    fn an_instance_variable() {
        assert_leading("@rbs @name: String", &["String"]);
        assert_leading(
            "@rbs @age: Integer? --\n  how old is the person?\n  `nil` means it's unspecified.",
            &["Integer"],
        );
        assert_leading_rejected("@rbs @@name: String");
    }

    #[test]
    fn skip() {
        assert_leading("@rbs skip", &[]);
        assert_leading("@rbs skip -- because", &[]);
        assert_leading_rejected("@rbs skip Foo");
    }

    #[test]
    fn module_self() {
        assert_leading("@rbs module-self: _Each[String]", &["String"]);
        assert_leading("@rbs module-self: Comparable", &["Comparable"]);
        assert_leading("@rbs module-self: Minitest::Test -- depending on assertion methods", &["Minitest::Test"]);
        assert_leading("@rbs module-self: Foo::_Each[Bar]", &["Foo", "Bar"]);
        assert_leading(
            "@rbs module-self: ::Foo[Bar, Baz]",
            &["::Foo", "Bar", "Baz"],
        );
        assert_leading_rejected("@rbs module-self: Foo[Bar,]");
        assert_leading_rejected("@rbs module-self: foo");
        assert_leading_rejected("@rbs module-self Foo");
    }

    #[test]
    fn what_rbs_does_not_read_at_rbs() {
        // RBS 4.3 does not read these
        assert_leading_rejected("@rbs generic T");
        assert_leading_rejected("@rbs inherits Foo");
        assert_leading_rejected("@rbs use Foo::*");
        assert_leading_rejected("@rbs!");
        assert_leading_rejected("@rbs override");
        assert_leading_rejected("@rbs");
        assert_leading_rejected("(Foo) -> Bar");
        assert_leading_rejected("# @rbs (Foo) -> Bar");
    }

    #[test]
    fn a_type() {
        assert_trailing(": String?", &["String"]);
        assert_trailing(": [Integer, String]", &["Integer", "String"]);
        assert_trailing(": ^() -> void", &[]);
        assert_trailing(": void", &[]);
        assert_trailing(": self | class | instance", &[]);
    }

    #[test]
    fn a_trailing_annotation_has_no_description_and_nothing_after_the_type() {
        assert_trailing_rejected(": Foo -- description");
        assert_trailing_rejected(": Foo Bar");
        assert_trailing_rejected(": see Foo for details");
        assert_trailing_rejected(": Foo is great");
        assert_trailing_rejected(":");
        assert_trailing_rejected(": String[");
        assert_trailing_rejected(": (Foo");
        assert_trailing_rejected(": Foo)");
        // But it can have a comment of the `#` kind
        assert_trailing(": Foo # and Bar", &["Foo"]);
    }

    #[test]
    fn aliases_of_classes_and_modules() {
        assert_trailing(": class-alias", &[]);
        assert_trailing(": module-alias", &[]);
        assert_trailing(": class-alias Foo", &["Foo"]);
        assert_trailing(": module-alias ::Foo::Bar", &["::Foo::Bar"]);
        assert_trailing_rejected(": class-alias foo");
        assert_trailing_rejected(": class-alias _Foo");
        assert_trailing_rejected(": class-alias Foo Bar");
        assert_trailing_rejected(": class-alias Foo[Bar]");
    }

    #[test]
    fn type_application() {
        assert_trailing("[String]", &["String"]);
        assert_trailing(
            "[Foo, ::Bar, Baz::Qux]",
            &["Foo", "::Bar", "Baz::Qux"],
        );
        assert_trailing_rejected("[]");
        assert_trailing_rejected("[Foo,]");
        assert_trailing_rejected("[Foo");
    }

    #[test]
    fn only_the_forms_that_rbs_has() {
        assert_trailing_rejected("Foo");
        assert_trailing_rejected(":Foo");
        assert_trailing_rejected(":nodoc:");
        assert_trailing_rejected(":nodoc");
    }
}
