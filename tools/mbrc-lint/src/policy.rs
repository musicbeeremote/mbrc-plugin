use crate::rules::Finding;
use crate::scan::{Block, Kind, Lang, SAFETY_ALLOWANCE, Scan};
use std::collections::BTreeSet;

pub fn check(scan: &Scan) -> Vec<Finding> {
    let mut permitted = BTreeSet::new();
    if scan.lang == Lang::Rust {
        for block in &scan.blocks {
            if let Some(start) = safety_start(block) {
                permitted.extend(block.lines[start..].iter().map(|line| line.number));
            }
        }
    }
    scan.commented.iter().filter(|line| !permitted.contains(*line)).map(|&line| Finding {
        line,
        end: line,
        rule: "no-comments",
        message: "Use types, functions, tests, or Markdown. Only required Rust safety contracts are allowed.".into(),
    }).collect()
}

fn safety_start(block: &Block) -> Option<usize> {
    let code = block.follows.as_deref()?;
    match block.kind {
        Kind::Line => {
            let start = block.lines.iter().rposition(|line| {
                line.text
                    .strip_prefix("SAFETY:")
                    .is_some_and(|s| !s.trim().is_empty())
            })?;
            let operation = code.split(['"', '/']).next()?;
            let has_unsafe = operation.match_indices("unsafe").any(|(i, _)| {
                let prefix = &operation[..i];
                let suffix = operation[i + 6..].trim_start();
                !prefix.ends_with(|c: char| c.is_alphanumeric() || c == '_')
                    && (suffix.starts_with('{')
                        || suffix.starts_with("impl ")
                        || suffix.starts_with("impl<"))
            });
            (has_unsafe && block.lines.len() - start <= SAFETY_ALLOWANCE).then_some(start)
        }
        Kind::Doc => {
            let signature = code.strip_prefix("pub ")?.trim_start();
            let signature = signature.strip_prefix("const ").unwrap_or(signature);
            let signature = signature.strip_prefix("async ").unwrap_or(signature);
            let signature = signature.strip_prefix("unsafe ")?;
            if !(signature.starts_with("fn ")
                || signature.starts_with("extern ") && signature.contains(" fn "))
            {
                return None;
            }
            let start = block
                .lines
                .iter()
                .position(|line| line.text.trim() == "# Safety")?;
            let contract = &block.lines[start + 1..];
            (!contract.is_empty()
                && contract
                    .iter()
                    .all(|line| !line.text.trim().is_empty() && !line.text.starts_with('#')))
            .then_some(start)
        }
        Kind::Module => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::scan;

    fn rejected(source: &str, lang: Lang) -> Vec<usize> {
        check(&scan(source, lang))
            .into_iter()
            .map(|f| f.line)
            .collect()
    }

    #[test]
    fn rejects_every_comment_form_and_suppressions() {
        let source = "//! header\n/// docs\n// note\nx(); // tail\n/* a\nb\n*/\nx(/* inline */);\n// mbrc-lint: allow-file no-comments";
        for lang in [Lang::Rust, Lang::CSharp] {
            assert_eq!(rejected(source, lang), (1..=9).collect::<Vec<_>>());
        }
    }

    #[test]
    fn ignores_markers_in_literals() {
        assert!(rejected(r##"let url = r#"https://example.org/*"#;"##, Lang::Rust).is_empty());
        assert!(rejected(r#"var url = @"https://example.org/*";"#, Lang::CSharp).is_empty());
    }

    #[test]
    fn only_rust_safety_contracts_are_exempt() {
        let source = "/// summary\n/// # Safety\n/// p must be valid.\n#[unsafe(no_mangle)]\npub unsafe extern \"C\" fn read(p: *const u8) {\n// note\n// SAFETY: p is valid by contract.\nlet n = unsafe { *p };\n}\n// SAFETY: immutable data.\nunsafe impl Sync for Data {}";
        assert_eq!(rejected(source, Lang::Rust), [1, 6]);
        assert_eq!(rejected(source, Lang::CSharp), [1, 2, 3, 6, 7, 10]);
    }

    #[test]
    fn rejects_unrelated_or_empty_safety_claims() {
        let source = "// SAFETY: unrelated\nsafe();\n/// # Safety\n/// unrelated\npub fn safe() {}\n// SAFETY:\nunsafe { f() }\n// SAFETY: unrelated\nlet s = \"unsafe {\";";
        assert_eq!(rejected(source, Lang::Rust), [1, 3, 4, 6, 8]);
    }
}
