use std::{error::Error, fs};

mod common;

/// `simple_app`, where `packs/foo` depends on `packs/baz` and not `packs/bar`,
/// with a file that refers to `Bar` and `Baz` only in inline RBS annotations
fn fixture_app(cache: bool) -> Result<common::Fixture, Box<dyn Error>> {
    let fixture = common::Fixture::new("simple_app");
    let packwerk_yml = fixture.path("packwerk.yml");
    let contents = fs::read_to_string(&packwerk_yml)?;
    fs::write(
        &packwerk_yml,
        contents.replace(
            "cache: false",
            if cache { "cache: true" } else { "cache: false" },
        ),
    )?;
    fs::write(
        fixture.path("packs/foo/app/services/typed.rb"),
        "\
class Typed
  # @rbs (Bar) -> void
  def go(bar); end

  attr_reader :baz #: Baz?

  # This is about Bar, and not a type
  #: see Bar for details
  def other; end # :nodoc: Bar
end
",
    )?;
    Ok(fixture)
}

fn check_stdout(
    fixture: &common::Fixture,
    args: &[&str],
) -> Result<String, Box<dyn Error>> {
    let args = [args, &["check"]].concat();
    let output = common::pks(fixture, &args).get_output().clone();
    Ok(
        String::from_utf8_lossy(&strip_ansi_escapes::strip(output.stdout))
            .to_string(),
    )
}

#[test]
fn test_check_finds_the_constants_in_inline_rbs_annotations(
) -> Result<(), Box<dyn Error>> {
    for args in [&[][..], &["--experimental-parser"]] {
        let fixture = fixture_app(false)?;
        let stdout = check_stdout(&fixture, args)?;

        // `Bar` is in the signature of `go`, and `packs/foo` does not depend
        // on `packs/bar`
        assert!(
            stdout.contains(
                "packs/foo/app/services/typed.rb:2:10\nDependency violation: `::Bar` belongs to `packs/bar`, but `packs/foo/package.yml` does not specify a dependency on `packs/bar`."
            ),
            "{args:?}: {stdout}"
        );
        assert!(
            stdout.contains(
                "packs/foo/app/services/typed.rb:2:10\nPrivacy violation: `::Bar` is private to `packs/bar`, but referenced from `packs/foo`"
            ),
            "{args:?}: {stdout}"
        );

        // `Baz` is the type of `baz`, and `packs/foo` does depend on `packs/baz`
        assert!(!stdout.contains("typed.rb:5"), "{args:?}: {stdout}");
        // And the prose, the comment that isn't a type, and `:nodoc:` are not
        // references
        for line in 7..=9 {
            assert!(
                !stdout.contains(&format!("typed.rb:{line}")),
                "{args:?}: {stdout}"
            );
        }
    }
    Ok(())
}

#[test]
fn test_check_finds_the_same_with_the_cache() -> Result<(), Box<dyn Error>> {
    for args in [&[][..], &["--experimental-parser"]] {
        let fixture = fixture_app(true)?;
        let first = check_stdout(&fixture, args)?;
        let second = check_stdout(&fixture, args)?;

        assert!(first.contains("typed.rb:2:10\nDependency violation: `::Bar`"));

        // Violations at the same place come in any order, from run to run
        let sorted = |output: &str| {
            let mut lines: Vec<String> =
                output.lines().map(str::to_owned).collect();
            lines.sort();
            lines
        };
        assert_eq!(sorted(&first), sorted(&second), "{args:?}");
    }
    Ok(())
}

#[test]
fn test_update_records_the_violations_in_inline_rbs_annotations(
) -> Result<(), Box<dyn Error>> {
    let fixture = fixture_app(false)?;
    common::pks(&fixture, &["update"]);

    let todo = fs::read_to_string(fixture.path("packs/foo/package_todo.yml"))?;
    assert!(todo.contains("packs/foo/app/services/typed.rb"), "{todo}");

    common::pks(&fixture, &["check"]).success();
    Ok(())
}
