use std::collections::{BTreeMap, BTreeSet};

use crate::error::{FieldDiff, MatchFailure};
use crate::extract::Extraction;
use crate::load::{AppProfile, Catalog, Example};

impl Catalog {
    /// Runs every profile against its own examples. A family member is checked
    /// with its inherited patterns.
    ///
    /// An example passes when the extracted fields equal `expect` exactly.
    ///
    /// # Errors
    ///
    /// Returns every example that does not pass, including a site example whose
    /// address is not on one of the profile's hosts.
    pub fn run_examples(&self) -> Result<(), Vec<MatchFailure>> {
        let mut failures = Vec::new();
        for app in &self.apps {
            for (index, example) in app.examples.iter().enumerate() {
                if let Some(name) = &example.app_name {
                    failures.extend(check_not_selected(self, app, index, example, name));
                } else {
                    let result = app.extract_with(&example.input, example.method_value.as_deref());
                    failures.extend(check(&app.path, index, example, Some(result)));
                }
            }
        }
        for site in &self.sites {
            for (index, example) in site.examples.iter().enumerate() {
                let result = site.extract(&example.input);
                failures.extend(check(&site.path, index, example, result));
            }
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(failures)
        }
    }
}

/// A negative example: no bundle id of the profile, with this application
/// name, may select the profile.
fn check_not_selected(
    catalog: &Catalog,
    app: &AppProfile,
    index: usize,
    example: &Example,
    name: &str,
) -> Option<MatchFailure> {
    let selected = app.bundle_ids().iter().any(|bundle| {
        catalog
            .app(bundle, name)
            .is_some_and(|found| found.id() == app.id())
    });
    selected.then(|| MatchFailure {
        file: app.path.clone(),
        line: example.line,
        index,
        input: example.input.clone(),
        matched_against: None,
        too_long: false,
        matched: false,
        selected_by_name: Some(name.to_owned()),
        diff: Vec::new(),
    })
}

/// `result` is `None` when the profile does not apply to the input at all,
/// which fails even if the example expects no fields.
fn check(
    file: &str,
    index: usize,
    example: &Example,
    result: Option<Extraction>,
) -> Option<MatchFailure> {
    let expect = example.expect.clone().unwrap_or_default();
    // An input that is too long was not matched at all: `{}` does not describe
    // it, even though no field was extracted.
    if result
        .as_ref()
        .is_some_and(|result| result.text.is_some() && result.fields == expect)
    {
        return None;
    }
    let too_long = result.as_ref().is_some_and(|result| result.text.is_none());
    let (matched_against, matched, actual) = match result {
        Some(result) => (result.text, result.matched, result.fields),
        None => (None, false, BTreeMap::new()),
    };
    let names: BTreeSet<&String> = expect.keys().chain(actual.keys()).collect();
    let diff = names
        .into_iter()
        .filter(|name| expect.get(*name) != actual.get(*name))
        .map(|name| FieldDiff {
            name: name.clone(),
            expected: expect.get(name).cloned(),
            actual: actual.get(name).cloned(),
        })
        .collect();
    Some(MatchFailure {
        file: file.to_owned(),
        line: example.line,
        index,
        input: example.input.clone(),
        matched_against,
        too_long,
        matched,
        selected_by_name: None,
        diff,
    })
}
