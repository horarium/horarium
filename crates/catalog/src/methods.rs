//! The extraction methods that built-in app profiles name (ADR-0019).
//!
//! The collector needs the method and its parameters before any title is
//! matched, and nothing else of the app catalog is loaded at run time yet, so
//! the profiles that name a method are embedded here. A test checks that every
//! profile in `catalog/apps/` that names a method is listed.

use crate::{Catalog, Kind, Method, Source};

const PROFILES: &[Source<'static>] = &[Source {
    kind: Kind::App,
    path: "catalog/apps/paseo.yaml",
    text: include_str!("../../../catalog/apps/paseo.yaml"),
}];

/// The method of one application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppMethod {
    /// The application the method is for.
    pub bundle_id: String,
    /// The `id` of its profile.
    pub profile: String,
    /// The method with its parameters.
    pub method: Method,
}

/// The method of every application whose built-in profile names one, one entry
/// for each bundle identifier of the profile.
///
/// # Panics
///
/// If an embedded profile does not load; the catalog tests catch that.
#[must_use]
pub fn built_in_methods() -> Vec<AppMethod> {
    let catalog = Catalog::load(PROFILES).expect("the embedded profiles are valid");
    catalog
        .apps()
        .iter()
        .filter_map(|app| Some((app, app.method()?)))
        .flat_map(|(app, method)| {
            app.bundle_ids().iter().map(move |bundle_id| AppMethod {
                bundle_id: bundle_id.clone(),
                profile: app.id().to_owned(),
                method: method.clone(),
            })
        })
        .collect()
}
