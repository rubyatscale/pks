// Derived from RBS (https://github.com/ruby/rbs): the splitting of comments in
// lib/rbs/ast/ruby/comment_block.rb and lib/rbs/inline_parser/.
// Copyright (C) 2019 Soutaro Matsumoto. All rights reserved.
// Used under the 2-clause BSD license, see inline_rbs/LICENSE-RBS.

//! The constants that inline RBS annotations refer to.
//!
//! ```ruby
//! class Order
//!   #: (Payments::Charge, ?Currency) -> Receipt
//!   def settle(charge, currency = nil)
//!   end
//!
//!   attr_reader :customer #: Customer?
//! end
//! ```
//!
//! `Payments::Charge`, `Currency`, `Receipt` and `Customer` are in comments,
//! so Prism finds no constants there. They are references all the same:
//! change the pack that defines `Currency`, and the signature of `settle` is
//! wrong.
//!
//! This follows RBS 4.3 (`docs/inline.md` there). `CommentBlock` splits comments
//! into blocks and finds the annotations in them, as RBS's
//! `AST::Ruby::CommentBlock` does, `parser` reads an annotation, and this
//! module maps what it finds to places in the file. An annotation that RBS
//! can't parse has no references, so neither has a comment like `#:nodoc:`.

mod lexer;
mod parser;

#[cfg(test)]
mod cases;

use crate::packs::parsing::{ruby::parse_utils::offsets_to_range, Range};
use line_col::LineColLookup;
use parser::{parse_leading, parse_trailing, TypeName};
use ruby_prism::{CommentType, ParseResult};
use std::collections::VecDeque;

/// The references in the annotations of a file, in the order of the file.
///
/// Resolving a reference needs the namespaces it is in, which the collector
/// knows. So it takes the references with `take_before` at each place where
/// the namespaces change: where a class or module starts and ends.
#[derive(Default)]
pub(super) struct InlineRbsReferences {
    pending: VecDeque<InlineReference>,
}

pub(super) struct InlineReference {
    /// The constant, as `Foo::Bar` or `::Foo`
    pub name: String,
    pub location: Range,
    /// Where the reference starts in the file
    offset: usize,
}

impl InlineRbsReferences {
    /// The references in the comments of `contents`, which `parse_result` is
    /// the result of parsing
    pub(super) fn new(
        contents: &str,
        parse_result: &ParseResult,
        lookup: &LineColLookup,
    ) -> Self {
        let comments: Vec<Comment> = parse_result
            .comments()
            .filter(|comment| comment.type_() == CommentType::InlineComment)
            .map(|comment| {
                let location = comment.location();
                Comment {
                    start: location.start() as usize,
                    end: location.end() as usize,
                }
            })
            .collect();

        // Most files have no annotation, and this is all that costs them
        if !comments
            .iter()
            .any(|comment| comment.may_start_annotation(contents))
        {
            return Self::default();
        }

        let mut references = vec![];
        for block in CommentBlock::build(contents, &comments) {
            for annotation in block.annotations() {
                annotation.references(contents, lookup, &mut references);
            }
        }
        references.sort_by_key(|reference| reference.offset);

        InlineRbsReferences {
            pending: references.into(),
        }
    }

    pub(super) fn take_before(
        &mut self,
        offset: usize,
    ) -> Vec<InlineReference> {
        let mut references = vec![];
        while self
            .pending
            .front()
            .is_some_and(|reference| reference.offset < offset)
        {
            references.push(self.pending.pop_front().expect("it has one"));
        }
        references
    }

    /// Drops the references that start before `offset`, those of code that
    /// is not read
    pub(super) fn skip_before(&mut self, offset: usize) {
        while self
            .pending
            .front()
            .is_some_and(|reference| reference.offset < offset)
        {
            self.pending.pop_front();
        }
    }
}

/// A `#` comment, by its offsets in the file, `#` included
#[derive(Clone, Copy)]
struct Comment {
    start: usize,
    end: usize,
}

impl Comment {
    fn text<'a>(&self, contents: &'a str) -> &'a str {
        &contents[self.start..self.end]
    }

    /// RBS takes `# ` away from the start of a comment, and if there is no
    /// space, only `#`
    fn prefix_len(&self, contents: &str) -> usize {
        if self.text(contents).starts_with("# ") {
            2
        } else {
            1
        }
    }

    /// The comment without its prefix
    fn body<'a>(&self, contents: &'a str) -> &'a str {
        &contents[self.start + self.prefix_len(contents)..self.end]
    }

    /// Whether the comment may start an annotation, be it after code or on a
    /// line of its own. `CommentBlock` says for sure.
    fn may_start_annotation(&self, contents: &str) -> bool {
        let text = self.text(contents);
        text.starts_with("#:")
            || text.starts_with("#[")
            || starts_with_at_rbs(self.body(contents))
    }
}

/// Whether the text starts with `@rbs`, as a word of its own: `/@rbs\b/`
fn starts_with_at_rbs(text: &str) -> bool {
    text.strip_prefix("@rbs").is_some_and(|rest| {
        !rest
            .chars()
            .next()
            .is_some_and(|c| c.is_alphanumeric() || c == '_')
    })
}

/// What Ruby's `\s` matches
fn is_whitespace(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r' | b'\n' | 0x0b | 0x0c)
}

#[derive(Clone, Copy)]
struct PlacedComment {
    comment: Comment,
    line: usize,
    /// In bytes, as Prism's
    column: usize,
    /// Whether there is no code before it in its line
    leading: bool,
}

/// Comments in consecutive lines and the same column, as RBS's
/// `AST::Ruby::CommentBlock` has them. Only the first can come after code.
struct CommentBlock<'a> {
    contents: &'a str,
    comments: Vec<PlacedComment>,
}

struct Annotation<'a> {
    block: &'a CommentBlock<'a>,
    /// The comments of the block that make the annotation, by index
    lines: std::ops::RangeInclusive<usize>,
    /// Whether it is in a trailing comment, `#: Foo`, and not in one that starts a
    /// line, `#: (Foo) -> Bar`. They are not alike.
    trailing: bool,
}

impl<'a> CommentBlock<'a> {
    fn build(contents: &'a str, comments: &[Comment]) -> Vec<Self> {
        let mut line_starts = vec![0];
        line_starts.extend(
            contents
                .bytes()
                .enumerate()
                .filter(|(_, byte)| *byte == b'\n')
                .map(|(index, _)| index + 1),
        );

        let placed = comments.iter().map(|comment| {
            let line = line_starts.partition_point(|&s| s <= comment.start) - 1;
            let line_start = line_starts[line];
            PlacedComment {
                comment: *comment,
                line,
                column: comment.start - line_start,
                leading: contents.as_bytes()[line_start..comment.start]
                    .iter()
                    .all(|&byte| is_whitespace(byte)),
            }
        });

        let mut blocks: Vec<Self> = vec![];
        for comment in placed {
            let continues = blocks.last().is_some_and(|block| {
                let last = block.comments.last().expect("a block has one");
                last.line + 1 == comment.line
                    && last.column == comment.column
                    && comment.leading
            });
            if continues {
                blocks
                    .last_mut()
                    .expect("it has one")
                    .comments
                    .push(comment);
            } else {
                blocks.push(CommentBlock {
                    contents,
                    comments: vec![comment],
                });
            }
        }
        blocks
    }

    /// Whether the block comes first in its line: `leading?`
    fn is_leading(&self) -> bool {
        self.comments[0].leading
    }

    fn text(&self, line: usize) -> &'a str {
        self.comments[line].comment.body(self.contents)
    }

    /// Whether the line starts an annotation: `leading_annotation?`
    fn is_annotation_start(&self, line: usize) -> bool {
        starts_with_at_rbs(self.text(line))
            || self.comments[line]
                .comment
                .text(self.contents)
                .starts_with("#:")
    }

    /// The annotations in the block, as RBS's `each_paragraph` and
    /// `trailing_annotation` find them
    fn annotations(&self) -> Vec<Annotation<'_>> {
        if !self.is_leading() {
            let first = self.comments[0].comment.text(self.contents);
            return if first.starts_with("#:") || first.starts_with("#[") {
                vec![Annotation {
                    block: self,
                    lines: 0..=self.comments.len() - 1,
                    trailing: true,
                }]
            } else {
                vec![]
            };
        }

        // An annotation is its first line and the ones after it that are
        // indented, and blank ones in between
        let mut annotations = vec![];
        let count = self.comments.len();
        let mut line = 0;
        while line < count {
            if !self.is_annotation_start(line) {
                line += 1;
                continue;
            }

            let start = line;
            let mut end = line;
            let mut current = line;
            while current + 1 < count {
                let text = self.text(current + 1);
                match text.bytes().position(|byte| !is_whitespace(byte)) {
                    Some(0) => break,
                    Some(_) => {
                        current += 1;
                        end = current;
                    }
                    None => current += 1,
                }
            }
            annotations.push(Annotation {
                block: self,
                lines: start..=end,
                trailing: false,
            });
            line = end + 1;
        }
        annotations
    }
}

impl Annotation<'_> {
    /// Adds the references in the annotation to `references`, if RBS can
    /// parse it
    fn references(
        &self,
        contents: &str,
        lookup: &LineColLookup,
        references: &mut Vec<InlineReference>,
    ) {
        // RBS parses the text of the comments without their prefixes, joined with
        // newlines, so a name's offset there and where its line starts say where it is.
        let mut text = String::new();
        let mut line_starts: Vec<(usize, usize)> = vec![];
        for line in self.lines.clone() {
            if !line_starts.is_empty() {
                text.push('\n');
            }
            let comment = self.block.comments[line].comment;
            line_starts.push((
                text.len(),
                comment.start + comment.prefix_len(contents),
            ));
            text.push_str(self.block.text(line));
        }

        let names: Option<Vec<TypeName>> = if self.trailing {
            parse_trailing(&text)
        } else {
            parse_leading(&text)
        };

        for (start, end) in names
            .into_iter()
            .flatten()
            .filter_map(|name| name.constant())
        {
            let line = line_starts.partition_point(|&(s, _)| s <= start) - 1;
            let (text_start, file_start) = line_starts[line];
            let offset = file_start + (start - text_start);
            let length = end - start;
            references.push(InlineReference {
                name: text[start..end].to_owned(),
                location: offsets_to_range(offset, offset + length, lookup),
                offset,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn references(source: &str) -> Vec<(String, usize, usize)> {
        let result = ruby_prism::parse(source.as_bytes());
        let lookup = LineColLookup::new(source);
        InlineRbsReferences::new(source, &result, &lookup)
            .take_before(usize::MAX)
            .into_iter()
            .map(|reference| {
                let Range {
                    start_row,
                    start_col,
                    ..
                } = reference.location;
                (reference.name, start_row, start_col)
            })
            .collect()
    }

    fn names(source: &str) -> Vec<String> {
        references(source)
            .into_iter()
            .map(|(name, ..)| name)
            .collect()
    }

    fn reference(
        name: &str,
        row: usize,
        column: usize,
    ) -> (String, usize, usize) {
        (name.to_owned(), row, column)
    }

    #[test]
    fn every_case_is_what_rbs_finds() {
        for (source, expected) in cases::CASES {
            assert_eq!(&names(source), expected, "{source}");
        }
    }

    #[test]
    fn no_part_of_a_case_makes_it_panic() {
        // Cuts every case at every point, in the middle of tokens and characters too
        for (source, _) in cases::CASES {
            for index in source
                .char_indices()
                .map(|(index, _)| index)
                .chain([source.len()])
            {
                names(&source[..index]);
                names(&source[index..]);
            }
        }
    }

    #[test]
    fn an_annotation_of_a_method() {
        let source = "\
class Calculator
  # @rbs (Integer, Foo::Bar) -> ::Baz
  def add(x, y) = x + y
end
";
        assert_eq!(
            references(source),
            [
                reference("Integer", 2, 10),
                reference("Foo::Bar", 2, 19),
                reference("::Baz", 2, 32),
            ]
        );
    }

    #[test]
    fn the_range_of_a_reference_is_the_one_of_the_constant() {
        let source = "# @rbs x: Foo::Bar\n";
        let result = ruby_prism::parse(source.as_bytes());
        let lookup = LineColLookup::new(source);
        let mut references = InlineRbsReferences::new(source, &result, &lookup);
        let references = references.take_before(usize::MAX);
        assert_eq!(references.len(), 1);
        assert_eq!(
            references[0].location,
            Range {
                start_row: 1,
                start_col: 10,
                end_row: 1,
                end_col: 19,
            }
        );
    }

    #[test]
    fn an_annotation_in_lines_of_a_comment() {
        let source = "\
# @rbs (Foo,
#       Bar) -> Baz
#    | (Qux) -> Zap
def m(x); end
";
        assert_eq!(
            references(source),
            [
                reference("Foo", 1, 8),
                reference("Bar", 2, 8),
                reference("Baz", 2, 16),
                reference("Qux", 3, 8),
                reference("Zap", 3, 16),
            ]
        );
    }

    #[test]
    fn annotations_for_a_method_and_its_parameters() {
        let source = "\
# Adds two numbers
#
# @rbs x: Integer -- the first
# @rbs y: Float --
#   the second, and not a Bar
# @rbs return: Numeric
def add(x, y); end
";
        // The description of `y` goes on in the lines that are indented
        assert_eq!(names(source), ["Integer", "Float", "Numeric"]);
    }

    #[test]
    fn prose_is_not_an_annotation() {
        assert_eq!(
            names("# This takes a Foo, and gives a Bar\ndef m; end\n"),
            [] as [&str; 0]
        );
        assert_eq!(names("#: see Foo for details\nx = 1\n"), [] as [&str; 0]);
        assert_eq!(names("x = 1 #:nodoc:\n"), [] as [&str; 0]);
        assert_eq!(names("x = 1 # [Foo]\n"), [] as [&str; 0]);
        assert_eq!(names("#  @rbs x: Foo\n"), [] as [&str; 0]);
    }

    #[test]
    fn an_annotation_that_rbs_cant_parse_has_no_references() {
        // The `Bar` is fine, and the annotation is not
        assert_eq!(names("# @rbs (Foo, Bar\ndef m; end\n"), [] as [&str; 0]);
        assert_eq!(names("# @rbs x: Foo Bar\ndef m; end\n"), [] as [&str; 0]);
        // The one that follows is read
        assert_eq!(
            names("# @rbs x: Foo Bar\n# @rbs y: Baz\ndef m; end\n"),
            ["Baz"]
        );
    }

    #[test]
    fn trailing_annotations() {
        let source = "\
class Person
  attr_reader :name #: String
  attr_accessor :email, :phone #: String?
  include Enumerable #[Entry]
  LIMIT = 1 #: Integer
  def age = 3 #: Years
end
";
        assert_eq!(
            references(source),
            [
                reference("String", 2, 23),
                reference("String", 3, 34),
                reference("Entry", 4, 23),
                reference("Integer", 5, 15),
                reference("Years", 6, 17),
            ]
        );
    }

    #[test]
    fn class_alias_annotations() {
        assert_eq!(
            names("MyObject = Object #: class-alias\n"),
            [] as [&str; 0]
        );
        assert_eq!(
            names("MyObject = object #: class-alias Object\n"),
            ["Object"]
        );
        assert_eq!(
            names("MyKernel = kernel #: module-alias ::Kernel\n"),
            ["::Kernel"]
        );
    }

    #[test]
    fn a_trailing_annotation_is_for_the_comment_that_has_code_before() {
        // `#:` of its own is the type of a method, and it isn't one here
        assert_eq!(names("#: Foo\nx = 1\n"), [] as [&str; 0]);
        // And the type of a method is not a type, in a trailing comment
        assert_eq!(names("x = 1 #: (Foo) -> Bar\n"), [] as [&str; 0]);
    }

    #[test]
    fn a_trailing_comment_that_is_followed_by_one_of_the_same_column() {
        // They are one block, as RBS has it, and as a whole it is not a type
        let source = "foo #: Foo\n    # @rbs x: Bar\n";
        assert_eq!(names(source), [] as [&str; 0]);
        // But as the next one is not in the column, it is of its own
        let source = "foo #: Foo\n  # @rbs x: Bar\n";
        assert_eq!(names(source), ["Foo", "Bar"]);
    }

    #[test]
    fn a_block_of_comments_is_of_the_same_column() {
        let source = "\
  # @rbs x: Foo
    # @rbs y: Bar
  def m(x, y); end
";
        // Comments in different columns are different blocks
        assert_eq!(names(source), ["Foo", "Bar"]);

        // A comment in another column is another block, not more of the description
        let source = "# @rbs x: Foo --\n#   Bar\n  #   Baz\n";
        assert_eq!(names(source), ["Foo"]);
        let source = "# @rbs x: Foo\n#   Bar\n";
        assert_eq!(names(source), [] as [&str; 0]);
    }

    #[test]
    fn an_annotation_goes_on_in_the_lines_that_are_indented() {
        let source = "# @rbs x: Foo\n#   | Bar\n#\n#   | Baz\n# @rbs y: Qux\n";
        assert_eq!(names(source), ["Foo", "Bar", "Baz", "Qux"]);

        // A line that isn't indented ends the annotation, and is prose
        let source = "# @rbs x: Foo\n# | Bar\n";
        assert_eq!(names(source), ["Foo"]);
    }

    #[test]
    fn at_rbs_without_a_space_after_the_hash() {
        assert_eq!(names("#@rbs x: Foo\n"), ["Foo"]);
        assert_eq!(names("#@rbs (Foo) -> Bar\n"), ["Foo", "Bar"]);
        // The `@rbs` is a word of its own
        assert_eq!(names("# @rbsx: Foo\n"), [] as [&str; 0]);
    }

    #[test]
    fn crlf_lines() {
        let source = "# @rbs x: Foo\r\n# @rbs y: Bar\r\nx = 1 #: Baz\r\n";
        assert_eq!(
            references(source),
            [
                reference("Foo", 1, 10),
                reference("Bar", 2, 10),
                reference("Baz", 3, 9),
            ]
        );
    }

    #[test]
    fn what_is_not_a_comment_is_not_read() {
        assert_eq!(
            names("=begin\n# @rbs x: Foo\n#: Foo\n=end\n"),
            [] as [&str; 0]
        );
        assert_eq!(
            names("x = <<~EOS\n  # @rbs x: Foo\nEOS\n"),
            [] as [&str; 0]
        );
        assert_eq!(names("x = \"#: Foo\"\n"), [] as [&str; 0]);
        assert_eq!(names("__END__\n# @rbs x: Foo\n"), [] as [&str; 0]);
    }

    #[test]
    fn characters_that_are_not_ascii() {
        // The column is in bytes, as the one of every reference
        let source = "é = 'ü'; x = 1 #: Foo\n";
        assert_eq!(references(source), [reference("Foo", 1, 20)]);

        // A name can have them, but they can't open it
        assert_eq!(
            names("# @rbs (Foo日本語, Bar) -> Baz\n"),
            ["Foo日本語", "Bar", "Baz"]
        );
        assert_eq!(names("# @rbs (日本語, Bar) -> Baz\n"), [] as [&str; 0]);
    }

    #[test]
    fn references_come_out_in_the_order_of_the_file() {
        let source = "\
x = 1 #: A
# @rbs y: B
def m(y); end
z = 1 #: C
";
        assert_eq!(names(source), ["A", "B", "C"]);
    }

    #[test]
    fn taking_the_references_before_an_offset() {
        let source = "x = 1 #: A\ny = 1 #: B\nz = 1 #: C\n";
        let result = ruby_prism::parse(source.as_bytes());
        let lookup = LineColLookup::new(source);
        let mut references = InlineRbsReferences::new(source, &result, &lookup);

        let first_line = source.find('\n').unwrap();
        let taken: Vec<String> = references
            .take_before(first_line)
            .into_iter()
            .map(|reference| reference.name)
            .collect();
        assert_eq!(taken, ["A"]);

        // `B` is dropped, `C` is not
        references.skip_before(source.rfind("y = 1").unwrap() + 11);
        let rest: Vec<String> = references
            .take_before(usize::MAX)
            .into_iter()
            .map(|reference| reference.name)
            .collect();
        assert_eq!(rest, ["C"]);
    }

    #[test]
    fn a_file_without_annotations_has_no_references() {
        let source =
            "# frozen_string_literal: true\n\n# A comment\nclass Foo; end\n";
        assert!(names(source).is_empty());
        assert!(names("").is_empty());
    }
}
