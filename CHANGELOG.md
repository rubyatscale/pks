# Changelog

## Unreleased

### Changes

#### pks parses Ruby with Prism

pks now parses Ruby with [Prism](https://github.com/ruby/prism), the parser
Ruby itself has used since 3.4, in place of lib-ruby-parser, which supports
Ruby syntax only up to 3.1 and is no longer maintained. Files that use newer
syntax, such as Ruby 3.2's anonymous argument forwarding (`def foo(*) =
bar(*)`), no longer fail to parse, so pks finds their references and no longer
warns about them.

On files that lib-ruby-parser could parse, the references and definitions pks
finds are the same, except where newer Rubies read code differently, since
pks reads Ruby as its newest version, 4.0, does. In a block that names no
parameters, `it` is the block's parameter, not a method call, so with
`--experimental-parser` it no longer makes a class count as defined. pks also
warns about syntax that newer Rubies reject, such as `a[k: 1] = v`.

The syntax errors it warns about read as Prism words them, and a reference in
a file with an error can be found where it wasn't before, since Prism recovers
more of the file.

Building pks from source now needs a C compiler.

#### pks finds the constants in inline RBS annotations

pks now reads the constants in the annotations of [inline
RBS](https://github.com/ruby/rbs/blob/master/docs/inline.md), which are in
comments, as references, as it does the ones in code. In

```ruby
class Order
  #: (Payments::Charge, ?Currency) -> Receipt
  def settle(charge, currency = nil)
  end

  attr_reader :customer #: Customer?
end
```

`Payments::Charge`, `Currency`, `Receipt` and `Customer` are references
from `Order`'s pack. So pks may find new references and violations, with and
without `--experimental-parser`, and `pks update` records them in
`package_todo.yml`. Their locations are the ones of the constants in the
comment.

pks reads what RBS 4.3 does: `# @rbs ...`, `#: ...` before a method, a
trailing `#: ...`, and a trailing `#[...]`. An annotation that RBS can't
parse has no references, so a comment that only looks like one, as `#:nodoc:`,
has none. Type variables, `self`, `void`, literals and the like aren't
constants, and nor are the names of interfaces and aliases, as `_Each`, but
their namespaces are: `Foo` in `Foo::_Each`. A reference in a comment is in
the namespaces of the class or module that the comment is in.

pks doesn't read the annotations in ERB and Builder templates, nor the forms
that RBS 4.3 itself doesn't read, as `@rbs generic`, `@rbs inherits` and
`@rbs!`.

#### No Intel macOS binary

Releases no longer include a binary for Intel Macs (`x86_64-apple-darwin`),
and the Apple Silicon binary is built on macOS 26.

#### pks doesn't descend into a symlinked directory

pks walks the app with [dua-core](https://crates.io/crates/dua-core) in place
of jwalk, which is no longer maintained, and which followed symlinks. Like
packwerk's globs, pks still reads a symlink to a file, but no longer descends
into a symlinked directory, so it no longer finds the files or packs in one. A
link to a directory that contains it, such as `loop -> ..`, made pks list the
same files and packs over and over, and no longer does.

### Fixes

#### `--experimental-parser` names a class written from the top level

With `--experimental-parser`, pks gave a class or module written from the top
level, as `class ::Foo`, the name `::::Foo`, or `::Outer::::Foo` inside
`module Outer`, and gave the constants defined in it the same prefix. A
constant assigned from the top level, as `::BAR = 1` inside `module Outer`,
was `::Outer::::BAR`. A reference to one was found only from inside another
`class ::Foo` written the same way, and then under that name, as
`::::Foo::BAR`. Others were missed, as was a reference written inside
`class ::Foo` to a constant that `class Foo::Bar` defines. pks now names them
as Ruby does, `::Foo` and `::Foo::BAR`, so it may find new references and
violations. A violation that a `package_todo.yml` records under a `::::` name
is reported again under the new name, and the old entry as stale, until you
run `pks update`.

A class reopened this way, as `class ::String` inside `module CoreExt`, now
counts as defined in its pack, as a `class String` at the top level of a file
does. So `expose-monkey-patches` lists it, and a reference to `String` from
another pack is a reference to that pack.

Without `--experimental-parser`, pks still looks up a constant written inside
`class ::Foo` as packwerk does, so `Bar` written there is never `::Foo::Bar`.
It's missed, or taken for a top-level `::Bar`.

#### `--experimental-parser` looks up an association from its model's name

With `--experimental-parser`, pks looked up the class of an association, as
`has_many :tacos`, as Ruby looks up a constant written where it's declared.
Rails looks it up from the model's name: in `class Outer::Foo`, as
`Outer::Foo::Taco`, `Outer::Taco`, then `Taco`, and in `class ::Foo` inside
`module Outer`, as `Foo::Taco`, then `Taco`. pks now does too, so in
`class Outer::Foo` it finds `Outer::Taco` where it found `Taco`, and in
`class ::Foo` it no longer takes `Outer::Taco` for the class.

When the class has the model's own name, as `has_many :tacos` in `class Taco`
inside `module Outer`, Rails tries `::Taco` first, and where there's none, looks
it up from the model's name, as `Outer::Taco::Taco`. pks now does too, where it
found the model itself.

In a module, as a concern's `included` block, Rails looks up the class from the
name of each model that includes the module, directly or through other
modules. pks now finds those models from the `include` and `prepend` calls in
the app's classes and modules, and looks up the class from each one's name, so
one association can reference a class for each model. Where no class in the
app includes the module, pks looks it up from the module's name, as before. In
a controller, inherited_resources looks up the class of `belongs_to :taco` from
the controller's namespaces, and one given as `class_name:` from the top level,
and pks now does too, where it looked in the controller itself first.

A `package_todo.yml` entry for a violation that moves is stale until you run
`pks update`.

#### `--experimental-parser` names a constant written through `Object`

The constants of `Object` are the top level's, so `class Object::Bar` inside
`module CoreExt` defines `::Bar`, as does `class Bar` inside a `class Object`
at the top level of a file. With `--experimental-parser`, pks named these
`::CoreExt::Object::Bar` and `::Object::Bar`. It now names them as Ruby does:
`::Bar`, or, where the app defines an `Object` in a namespace around it, as
`CoreExt::Object`, `::CoreExt::Object::Bar`. A reference written
`::Object::Bar` now resolves to `::Bar` too, as does one written `Object::Bar`
where no namespace around it defines an `Object`. A `class Object` inside a
namespace is still the namespace's own, as in Ruby.

#### `--experimental-parser` finds the constants of `Kernel` and `BasicObject`

`Object` includes `Kernel` and inherits from `BasicObject`, so Ruby finds a
constant that either defines, as `class BasicObject::Foo` or `FOO = 1` in
`module Kernel`, from anywhere, as `Foo` or `::Foo`, after the top level's own.
With `--experimental-parser`, pks now does too, except where Rails looks up the
class of an association from its model's name, which takes only a class of the
very name it looks for.

#### pks finds what packwerk finds around a name written from the top level

Without `--experimental-parser`, pks differed from packwerk in three cases,
and now matches it:

- In `module Outer; class ::Burrito`, packwerk names the class
  `::Outer::::Burrito` and finds no constant for it. pks took it for a
  reference to `Outer`, in the pack that defines `Outer`. In
  `module Aa; module Bb; class ::Cee`, packwerk takes `::Aa::Bb::::Cee` for a
  reference to `Aa`, where pks took it for one to `Aa::Bb`.
- After `class ::Taco` or `::Taco = 1` at the top level of a file, packwerk
  counts a `Taco` or `::Taco` written anywhere else in the file, inside the
  class too, as a reference, since it names the definition `::::Taco`. pks took
  it for the file's own, as it did a constant defined in the class, as
  `Taco::Shell` after `class ::Taco; class Shell`.
- packwerk names a class or module defined in a `class_eval` block, or in a
  `Class.new` or `Module.new` block assigned to a constant, inside the block's
  receiver or the constant. It takes `class Cee` in
  `module Aa; Bb.class_eval do` for a reference to `::Aa::Bb::Cee`, and
  `class ::Cee` there for one to `::Aa::Bb::::Cee`, whose parent is `Aa`. pks
  left out `Bb`. As in packwerk, a class defined in a block passed with `&.`
  or to `super` is now no reference.

So `pks check` may report a violation it didn't, or no longer report one, and a
`package_todo.yml` entry for one it no longer reports is stale until you run
`pks update`.

## 0.7.0

### Features

#### `pks list-references` lists the references between packs

`pks list-references` prints, as JSON, every reference from one pack to a
constant that another pack defines, with any violations `pks check` finds in
it, recorded or not. Each violation says whether a `package_todo.yml` records
it and whether the pack enforcing it is strict. A reference that the packs'
rules allow, such as one covered by a declared dependency, is listed with no
violations. So this shows how other packs use a pack, which `package_todo.yml`
files alone can't. Unlike `check`, it exits 0 when references have violations.

`--defining-pack` and `--referencing-pack` limit the list to references to or
from the packs they name, and each can be given more than once. Given both, a
reference must match both. With `--referencing-pack`, pks reads only those
packs' files, so it takes less time and memory in a large app.

pks keeps no source positions in ERB, so a reference in an ERB file has a null
`line` and `column`, and the file's references to one constant are listed once.
`schema/list-references-output.json` describes the output.

### Fixes

#### pks warns about files it can't parse

A file that pks couldn't parse gave it some or none of its references, and
nothing said so, so `pks check` could pass with violations in that file. pks
now warns on stderr, naming the file and its first syntax error, with the line
in a Ruby file. A file with a syntax error isn't cached, so the warning comes
back on every run until the file is fixed.

pks's parser can't read some newer Ruby syntax, such as Ruby 3.2's anonymous
argument forwarding (`def foo(*) = bar(*)`), so files that use it get this
warning too.

#### References after a `<%==` tag are no longer missed

pks read Rails' `<%== %>` tag, which outputs without escaping, as Ruby that
starts with `=`. That doesn't parse, so in an ERB file with one, the tag's
references and every reference after it were missed. `<%==` is now read like
`<%=`, so `pks check` can report violations it missed before.

#### `--print-files` no longer breaks JSON output

`-p` printed its "Started processing" and "Finished processing" lines to
stdout, ahead of the JSON from `check -o json` and `list-references`, so the
output didn't parse. They now go to stderr.

## 0.6.0

### Features

#### `pks rm` removes a pack

`pks rm packs/foo` deletes the pack's directory, after removing every mention of
it from other packs: their `dependencies`, `ignored_dependencies` and
`visible_to` lists, and the violations their `package_todo.yml` files record on
it. A todo file with nothing left in it is deleted. Like `add-dependency`, it
rewrites each `package.yml` it changes, which drops the file's comments and puts
its keys in pks's order.

By default it won't remove a pack that other packs may still use. It first
looks for references from other packs to the pack's constants and lists any it
finds, because once the pack is gone `pks check` can no longer see them. It also
won't remove a pack with Ruby files under `lib/` that are outside the autoload
roots, since pks can't see references to the constants those files define. The
experimental parser reads definitions from every file, so with
`--experimental-parser` that check is skipped. `--force` removes the pack anyway
and leaves any remaining references for you to fix.

The root pack can't be removed. Neither can a pack with other packs inside it,
until those are removed.

### Fixes

#### ERB comments no longer hide or invent references

pks read every line of a multi-line `<%# %>` comment after the first as Ruby
code. Depending on what the comment said, references elsewhere in the file were
missed, sometimes all of them, and constants named inside the comment were
reported as references. ERB comments are now skipped, as packwerk does. This
changes results in both directions: references that were missed are now
reported, and a `package_todo.yml` entry recorded for a constant named inside a
comment is no longer found, so `pks check` reports it as stale until you run
`pks update`.

pks also found nothing at all in an ERB file whose first tag was an encoding
comment, such as `<%# encoding: iso-8859-1 %>`, unless it named UTF-8 or
ASCII-8BIT. Those files are now checked like any other, so they may show new
violations.

#### `<%%` in ERB no longer hides references

`<%%` writes a literal `<%`, but pks read the rest of the tag as Ruby, so a file
using it lost some or all of its references. It's now treated as text, as Rails
does. packwerk parses the literal as Ruby instead, so it fails on `<%%=` and can
report constants from inside other literals.

#### Upgrading pks invalidates cached results

Cached results didn't record which version of pks produced them, so after an
upgrade pks kept serving old results for files that hadn't changed, including
results the ERB fixes above correct. Each entry now includes the pks version, so
the first run after an upgrade re-reads every file.

#### `check -o json` and `-o csv` list each strict violation once

A strict violation that fails the run is both a new violation and a strict-mode
violation, and the JSON and CSV formats listed it once for each, as two
identical entries. JSON also counted both in `violation_count`, so it could
exceed the number of distinct violations. Each violation now appears once, and
`violation_count` counts distinct violations. Text output is unchanged.

#### `check <paths>` and `check-contents` no longer flag other files' entries as stale

When given paths, `pks check` treated a `package_todo.yml` entry for any file
it had not checked as if that file had been deleted, and reported it as stale.
So checking one file, as editor integrations do, failed whenever any other file
had an entry. `check-contents` behaved the same way. A run given paths now only
considers entries for files at or under those paths. An entry for a file that
was deleted or is no longer included is still reported as stale when the run is
given that file, a directory containing it, or `.`, as a full `pks check` does.

#### `check` and `check-contents` warn about paths that match no included file

A path argument that matched no included file was silently skipped, so a typo,
a path containing `..`, an absolute directory, or an absolute path through a
symlink checked nothing without saying so. `check` and `check-contents` now warn
on stderr, naming the argument and, where there is one, the path to pass
instead. An existing file that just isn't included, such as a README or the
Gemfile, is still skipped quietly, so passing every changed file doesn't warn
about each of them. The exit code and stdout are unchanged, so `-o json` and
`-o csv` output still parses.

#### pks no longer infers a class from a polymorphic association

pks read `belongs_to :event, polymorphic: true` as a reference to `Event`, so it
could report a privacy or dependency violation when another pack defined
`Event`. Rails reads a polymorphic association's class from a type column
(`event_type` by default) at runtime, so pks no longer reports a reference for
an association declared `polymorphic: true`. That includes one that sets
`class_name:`, which Rails 8.1 rejects there. Earlier versions use it only to
load the class for `counter_cache:`, which pks doesn't count as a reference.

The inherited_resources gem's `belongs_to` does load the class, so a
polymorphic `belongs_to` is still a reference in a class whose name ends in
`Controller`, or outside any class or module, as in an ActiveAdmin `register`
block.

A `package_todo.yml` entry recorded for an association pks now skips is no
longer found, so `pks check` reports it as stale until you run `pks update`. For
the same reason, `check-unused-dependencies` may now report a dependency that
only such an association used. packwerk still reports these references.

### Performance

#### A warm `pks check` skips reading files that haven't changed

The cache now records each file's modification time and size along with its
digest, and serves a file whose time and size both still match without reading
it. On a 51,000-file application this made a warm `pks check` 1.43 times as
fast. When either has changed, pks reads the file and compares digests as
before. On a filesystem that records times only to the second, where a
same-size edit within a second can keep both, it never takes the shortcut.

A tool that restores file times, such as `rsync -t`, `tar -p` or `cp -p`, can
put back different contents with the same size and time, and pks then serves
the old cached result. `touch` the file, or run with `--no-cache`, to check it
again.

## 0.5.0

### Breaking Changes

#### Strict mode tolerates violations already recorded in `package_todo.yml`

Any checker set to `strict` now fails only on references that are **not** already
recorded in a `package_todo.yml`. This matches packwerk's
`unlisted_strict_mode_violations`
([Shopify/packwerk#368](https://github.com/Shopify/packwerk/pull/368)).

This is not limited to privacy and dependencies. The filter is checker-agnostic,
so `enforce_layers: strict`, `enforce_visibility: strict` and strict folder
privacy relax in exactly the same way. If you are using one of those to hold a
boundary hard, this affects you too.

**Who is affected:** any project with a strict checker whose existing violations
are recorded in todo files. Previously `pks check` failed on every recorded strict
violation, so a strict package could only be green with no strict entries
recorded against it.

Entries always live in the **referencing** package's `package_todo.yml`, which is
not always the strict package. For `enforce_privacy`, `enforce_visibility` and
folder privacy the enforcing package is the one being referenced, so look in the
*other* package's file. For `enforce_dependencies` and `enforce_layers` the
enforcing package is the referencing package, so the entries are in the strict
package's own file.

**What changes, in `check`:** pks silently produces different (smaller) results
with no configuration change. Strict packages that were red because of
grandfathered violations go green. New references still fail, and a reference to
a different constant from an already-recorded file still fails.

**What changes, in `update`, and this is the half that touches committed files:**
previously `update` dropped every strict violation when regenerating todo files,
and a package left with no entries had its `package_todo.yml` deleted outright.
So `update` used to erase recorded strict entries, which silently un-did the
tolerance `check` now depends on. It preserves them now.

To be precise about the direction, because it is easy to read this as the
opposite: `update` never *adds* a strict entry. An unrecorded strict violation is
still not written, so strict mode cannot be adopted by running `update`. What
changed is that it stops **deleting** the entries that are already committed. If
your workflow previously relied on `update` clearing them, expect those lines to
survive where they used to disappear.

**Adopting strict mode:** run `update` while the checker is still `true`, commit
the todo files, then set it to `strict`. Flipping first does not work, because
`update` will not record violations for a package that is already strict. See
CHECKERS.md.

**No opt out:** there is no config flag, matching packwerk. `--ignore-recorded-violations`
is *not* a drop-in replacement for the old behaviour, because it also disables
recorded-violation filtering everywhere else and will surface every recorded
violation of every type in every package. It is useful for seeing what the todo
files are grandfathering:

```sh
pks check --ignore-recorded-violations
```

### Fixes

#### Recorded violations in strict packs match their `package_todo.yml` entries

`package_todo.yml` has no field for `strict`, so a recorded violation in a pack
with a strict checker never matched its entry. `check` reported it as a new
violation and reported its todo entry as stale. Neither happens now, and
`--ignore-recorded-violations` no longer prints a spurious stale-todo line for
those entries.

#### Removed stray debug output from the privacy checker

A leftover `dbg!` wrote two lines to stderr for every reference checked against
a pack's `private_constants`, in release builds too.

### Performance

#### `pks check` compiles the inflector's regexes once

Constant-name inflection compiled its regexes on every call, roughly 50k times
per run on a large codebase. They're now compiled once, which cut total CPU time
for `pks check` by about 45% on a large application.

### Distribution

#### Releases are built by cargo-dist

This is the first release built by cargo-dist. Each release now publishes
`pks-<target>.tar.xz` archives for macOS and Linux, a `.zip` for Windows, and
`pks-installer.sh` and `pks-installer.ps1` installer scripts. The old asset names
(`pks-mac.tar.gz`, `x86_64-unknown-linux-gnu.tar.gz` and
`aarch64-unknown-linux-gnu.tar.gz`) are no longer published, so anything that
downloads release assets by name needs updating.

The dotslash `pks` file is still published under the same name. It now points
at the new archives, and it covers Windows as well as macOS and Linux. See
[INSTALLATION.md](https://github.com/rubyatscale/pks/blob/v0.5.0/INSTALLATION.md).

### Internal

#### Replaced `serde_yaml` with `yaml_serde`

`serde_yaml` was discontinued in March 2024, and its `unsafe-libyaml` backend has
been unreleased since. pks now depends on
[`yaml_serde`](https://github.com/yaml/yaml-serde), the YAML organization's
maintained fork, which is backed by `libyaml-rs` from the same org.

`yaml_serde` is an API-compatible fork whose only substantive changes are `no_std`
support and lint cleanups, so this is behavior-preserving: the bytes pks writes to
`package.yml` and `package_todo.yml` are unchanged, as are its YAML parse error
messages. No action is required.

## 0.4.0

### Breaking Changes

#### `respect_gitignore` defaults to `true`

pks now respects `.gitignore` files by default. Files and directories matched by
`.gitignore`, `.git/info/exclude`, or your global gitignore (`core.excludesFile`)
are excluded from analysis.

**Who is affected:** any project that previously relied on pks analyzing gitignored
paths — for example, vendored code checked into `.gitignore`-excluded directories,
or generated files that matter for boundary checking.

**What changes:** pks silently produces different (smaller) results without any
configuration change. This is intentional: most projects want gitignored files
excluded, and the old behavior (analyze everything) was rarely desired.

**Opt out:** add the following to `packwerk.yml` to restore the previous behavior:

```yaml
respect_gitignore: false
```
