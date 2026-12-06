//! The changelog, as the "What's New" window shows it.
//!
//! `CHANGELOG.md` is built into the binary, so the window always describes the version that
//! is running and needs nothing from the network. It is read here into releases and blocks;
//! `elara-macos` lays them out.

use elara_macos::{ChangelogBlock, ChangelogRelease, TextSpan, WhatsNew};

/// The changelog of this version.
const CHANGELOG: &str = include_str!("../../../../CHANGELOG.md");

/// What the "What's New" window shows for the running version.
pub fn whats_new() -> WhatsNew {
    WhatsNew {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        releases: parse(CHANGELOG),
    }
}

/// Reads a changelog in the Keep a Changelog layout: `## [version] - date` for each
/// release, `###` for its sections, bullets and paragraphs under them. What comes before the
/// first release, and the link references at the end, are left out.
pub fn parse(text: &str) -> Vec<ChangelogRelease> {
    let mut releases: Vec<ChangelogRelease> = Vec::new();
    // A paragraph or bullet being read, which may go on over several lines.
    let mut open: Option<(bool, u8, String)> = None;
    // A code block being read: its indent, how many spaces its lines start with, its text.
    let mut code: Option<(u8, usize, String)> = None;

    fn close(releases: &mut [ChangelogRelease], open: &mut Option<(bool, u8, String)>) {
        let Some((bullet, indent, text)) = open.take() else {
            return;
        };
        let Some(release) = releases.last_mut() else {
            return;
        };
        let text = spans(&text);
        release.blocks.push(if bullet {
            ChangelogBlock::Bullet { indent, text }
        } else {
            ChangelogBlock::Paragraph { indent, text }
        });
    }

    for line in text.lines() {
        let leading = line.len() - line.trim_start().len();
        let rest = line.trim();

        if let Some((indent, margin, body)) = &mut code {
            if rest.starts_with("```") {
                let text = body.trim_end_matches('\n').to_owned();
                if let Some(release) = releases.last_mut() {
                    release.blocks.push(ChangelogBlock::Code {
                        indent: *indent,
                        text,
                    });
                }
                code = None;
            } else {
                let cut = leading.min(*margin);
                body.push_str(&line[cut..]);
                body.push('\n');
            }
            continue;
        }

        if let Some(heading) = rest.strip_prefix("## ") {
            close(&mut releases, &mut open);
            releases.push(release_heading(heading));
            continue;
        }
        if releases.is_empty() {
            continue;
        }
        if let Some(heading) = rest.strip_prefix("### ") {
            close(&mut releases, &mut open);
            let last = releases.last_mut().unwrap();
            last.blocks
                .push(ChangelogBlock::Heading(heading.to_owned()));
            continue;
        }
        if rest.starts_with("```") {
            close(&mut releases, &mut open);
            code = Some(((leading / 2) as u8, leading, String::new()));
            continue;
        }
        if is_link_reference(rest) {
            close(&mut releases, &mut open);
            continue;
        }
        if rest.is_empty() {
            close(&mut releases, &mut open);
            continue;
        }
        let indent = (leading / 2) as u8;
        if let Some(item) = rest.strip_prefix("- ") {
            close(&mut releases, &mut open);
            open = Some((true, indent, item.to_owned()));
        } else if let Some((_, _, text)) = &mut open {
            text.push(' ');
            text.push_str(rest);
        } else {
            open = Some((false, indent, rest.to_owned()));
        }
    }
    close(&mut releases, &mut open);
    releases
}

/// `[0.3.0] - 2026-11-30`, or `[Unreleased]`.
fn release_heading(heading: &str) -> ChangelogRelease {
    let (version, date) = match heading.split_once(" - ") {
        Some((version, date)) => (version, Some(date.trim())),
        None => (heading, None),
    };
    ChangelogRelease {
        version: version
            .trim()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_owned(),
        date: date.map(|date| spell_date(date).unwrap_or_else(|| date.to_owned())),
        blocks: Vec::new(),
    }
}

/// `2026-12-05` as `December 5, 2026`.
fn spell_date(date: &str) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let mut parts = date.split('-');
    let year: u32 = parts.next()?.parse().ok()?;
    let month: usize = parts.next()?.parse().ok()?;
    let day: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    let month = MONTHS.get(month.checked_sub(1)?)?;
    Some(format!("{month} {day}, {year}"))
}

/// A line such as `[0.3.0]: https://…`, which gives a link its address.
fn is_link_reference(line: &str) -> bool {
    line.starts_with('[') && line.contains("]: ")
}

/// Splits Markdown text into spans: `**bold**`, `` `code` ``, and `[links](…)`, which keep
/// their text only. Anything else is plain text.
fn spans(text: &str) -> Vec<TextSpan> {
    let mut out: Vec<TextSpan> = Vec::new();
    let mut plain = String::new();
    let mut rest = text;

    let flush = |plain: &mut String, out: &mut Vec<TextSpan>| {
        if !plain.is_empty() {
            out.push(TextSpan {
                text: std::mem::take(plain),
                ..Default::default()
            });
        }
    };

    while let Some(c) = rest.chars().next() {
        if let Some(after) = rest.strip_prefix("**") {
            if let Some(end) = after.find("**") {
                flush(&mut plain, &mut out);
                out.extend(
                    spans(&after[..end])
                        .into_iter()
                        .map(|span| TextSpan { bold: true, ..span }),
                );
                rest = &after[end + 2..];
                continue;
            }
        }
        if let Some(after) = rest.strip_prefix('`') {
            if let Some(end) = after.find('`') {
                flush(&mut plain, &mut out);
                out.push(TextSpan {
                    text: after[..end].to_owned(),
                    monospace: true,
                    ..Default::default()
                });
                rest = &after[end + 1..];
                continue;
            }
        }
        if let Some(after) = rest.strip_prefix('[') {
            if let Some(close) = after.find("](") {
                if let Some(end) = after[close + 2..].find(')') {
                    plain.push_str(&after[..close]);
                    rest = &after[close + 2 + end + 1..];
                    continue;
                }
            }
        }
        plain.push(c);
        rest = &rest[c.len_utf8()..];
    }
    flush(&mut plain, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(spans: &[TextSpan]) -> String {
        spans.iter().map(|span| span.text.as_str()).collect()
    }

    const SAMPLE: &str = r#"# Changelog

All notable changes are recorded here.

## [Unreleased]

### Fixed

- **A bug.** It was
  fixed.

## [0.2.1] - 2026-11-16

A bug-fix release.

### Fixed

- **Stuck windows.** Things got stuck.

  The cause: a [mistake](https://example.org).
  - one
  - two

  ```kdl
  overview {
      window-thumbnails
  }
  ```

- Use `screen-corners` to tune it.

[0.2.1]: https://github.com/example/compare/v0.2.0...v0.2.1
"#;

    #[test]
    fn releases_come_newest_first_with_their_dates_spelled_out() {
        let releases = parse(SAMPLE);
        let versions: Vec<_> = releases.iter().map(|r| r.version.as_str()).collect();
        assert_eq!(versions, ["Unreleased", "0.2.1"]);
        assert_eq!(releases[0].date, None);
        assert_eq!(releases[1].date.as_deref(), Some("November 16, 2026"));
    }

    #[test]
    fn a_release_is_read_into_headings_bullets_paragraphs_and_code() {
        let release = &parse(SAMPLE)[1];
        let kinds: Vec<String> = release
            .blocks
            .iter()
            .map(|block| match block {
                ChangelogBlock::Heading(h) => format!("heading {h}"),
                ChangelogBlock::Paragraph { indent, text: t } => format!("p{indent} {}", text(t)),
                ChangelogBlock::Bullet { indent, text: t } => format!("b{indent} {}", text(t)),
                ChangelogBlock::Code { indent, text } => format!("code{indent} {text}"),
            })
            .collect();
        assert_eq!(
            kinds,
            [
                "p0 A bug-fix release.",
                "heading Fixed",
                "b0 Stuck windows. Things got stuck.",
                "p1 The cause: a mistake.",
                "b1 one",
                "b1 two",
                "code1 overview {\n    window-thumbnails\n}",
                "b0 Use screen-corners to tune it.",
            ]
        );
    }

    #[test]
    fn lines_of_a_bullet_are_joined() {
        let release = &parse(SAMPLE)[0];
        assert_eq!(
            release.blocks[1],
            ChangelogBlock::Bullet {
                indent: 0,
                text: vec![
                    TextSpan {
                        text: "A bug.".into(),
                        bold: true,
                        ..Default::default()
                    },
                    TextSpan {
                        text: " It was fixed.".into(),
                        ..Default::default()
                    },
                ],
            }
        );
    }

    #[test]
    fn code_in_text_is_marked_and_links_keep_only_their_text() {
        let spans = spans("Use `screen-corners`, see [the guide](docs/GUIDE.md).");
        assert_eq!(text(&spans), "Use screen-corners, see the guide.");
        assert!(spans
            .iter()
            .any(|s| s.monospace && s.text == "screen-corners"));
    }

    #[test]
    fn the_built_in_changelog_has_this_version() {
        let whats_new = whats_new();
        assert!(!whats_new.releases.is_empty());
        // Every release but work in progress names the version it describes, and this
        // version is among them, unless it has not been released yet.
        let listed = whats_new
            .releases
            .iter()
            .any(|release| release.version == whats_new.version);
        let unreleased = whats_new.releases[0].version == "Unreleased";
        assert!(
            listed || unreleased,
            "{} is not in the changelog",
            whats_new.version
        );
        for release in &whats_new.releases {
            assert!(
                !release.blocks.is_empty(),
                "{} has no notes",
                release.version
            );
        }
    }
}
