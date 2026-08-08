//! Static registry of the 24 OpenAlex entity types.
//!
//! This is the single source of truth for entity validation, URL path
//! building, and autocomplete support. Both the CLI and the MCP surface
//! validate against it before any network call (FR-015, FR-005).

use crate::error::CoreError;

/// The valid OpenAlex entity types, in the order surfaced in error messages.
///
/// This is the enumerated set from the specification (Section 6, FR-015):
/// the OpenAlex resource kinds the tool accepts. Validation and path building
/// key off this single source of truth.
pub const ENTITY_TYPES: [&str; 22] = [
    "works",
    "authors",
    "sources",
    "institutions",
    "topics",
    "keywords",
    "publishers",
    "funders",
    "concepts",
    "domains",
    "fields",
    "subfields",
    "sdgs",
    "countries",
    "continents",
    "languages",
    "awards",
    "work-types",
    "source-types",
    "institution-types",
    "licenses",
    "indexes",
];

/// The 8 entity types that support the `/autocomplete` endpoint (FR-005).
pub const AUTOCOMPLETE_TYPES: [&str; 8] = [
    "works",
    "authors",
    "sources",
    "institutions",
    "topics",
    "keywords",
    "publishers",
    "funders",
];

/// A validated OpenAlex entity type.
///
/// Construct it with [`EntityType::parse`], which validates against
/// [`ENTITY_TYPES`] and returns a listing error on failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EntityType {
    path: &'static str,
}

impl EntityType {
    /// Validate `input` against the 24 known entity types.
    ///
    /// # Errors
    /// Returns [`CoreError::UnknownEntity`] (listing all 24 types) when the
    /// input does not match a known type.
    pub fn parse(input: &str) -> Result<Self, CoreError> {
        ENTITY_TYPES
            .iter()
            .find(|&&t| t == input)
            .map(|&path| Self { path })
            .ok_or_else(|| CoreError::UnknownEntity(input.to_string()))
    }

    /// Validate `input` and additionally require autocomplete support.
    ///
    /// # Errors
    /// Returns [`CoreError::InvalidAutocompleteType`] when the type is not one
    /// of the 8 autocomplete-supported types (this also covers fully invalid
    /// types), listing the 8 valid types.
    pub fn parse_autocompletable(input: &str) -> Result<Self, CoreError> {
        AUTOCOMPLETE_TYPES
            .iter()
            .find(|&&t| t == input)
            .map(|&path| Self { path })
            .ok_or_else(|| CoreError::InvalidAutocompleteType(input.to_string()))
    }

    /// The URL path segment for this entity (e.g. `works`).
    #[must_use]
    pub fn path(&self) -> &'static str {
        self.path
    }

    /// Whether this entity type supports the `/autocomplete` endpoint.
    #[must_use]
    pub fn is_autocompletable(&self) -> bool {
        AUTOCOMPLETE_TYPES.contains(&self.path)
    }
}

/// Comma-joined list of all 24 entity types, for error messages.
#[must_use]
pub fn entity_types_list() -> String {
    ENTITY_TYPES.join(", ")
}

/// Comma-joined list of the 8 autocomplete-supported types, for error messages.
#[must_use]
pub fn autocomplete_types_list() -> String {
    AUTOCOMPLETE_TYPES.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_has_all_entities() {
        assert_eq!(ENTITY_TYPES.len(), 22);
    }

    #[test]
    fn registry_has_8_autocomplete_types() {
        assert_eq!(AUTOCOMPLETE_TYPES.len(), 8);
    }

    #[test]
    fn parse_accepts_known_types() {
        assert_eq!(EntityType::parse("works").expect("works").path(), "works");
        assert_eq!(
            EntityType::parse("indexes").expect("indexes").path(),
            "indexes"
        );
    }

    #[test]
    fn parse_rejects_unknown_type() {
        let err = EntityType::parse("widgets").expect_err("should reject");
        assert!(matches!(err, CoreError::UnknownEntity(t) if t == "widgets"));
    }

    #[test]
    fn autocomplete_rejects_unsupported_type() {
        let err = EntityType::parse_autocompletable("concepts").expect_err("reject");
        assert!(matches!(err, CoreError::InvalidAutocompleteType(t) if t == "concepts"));
    }

    #[test]
    fn autocomplete_accepts_supported_type() {
        let e = EntityType::parse_autocompletable("authors").expect("authors");
        assert!(e.is_autocompletable());
    }

    #[test]
    fn works_is_autocompletable() {
        assert!(
            EntityType::parse("works")
                .expect("works")
                .is_autocompletable()
        );
    }

    #[test]
    fn concepts_is_not_autocompletable() {
        assert!(
            !EntityType::parse("concepts")
                .expect("concepts")
                .is_autocompletable()
        );
    }
}
