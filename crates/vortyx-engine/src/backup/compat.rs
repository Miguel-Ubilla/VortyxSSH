use semver::Version;

/// How the version that wrote a backup relates to the one reading it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compat {
    /// Written by this very version.
    Same,
    /// Written by an older version: whatever has been added since is not in the file, and
    /// keeps its current value on import.
    Older,
    /// Written by a newer version: the file may carry settings this one does not know and
    /// would drop, so updating first is advised.
    Newer,
    /// The version could not be read; nothing can be said about it.
    Unknown,
}

/// Compares the version stored in a backup with the running one.
pub fn compare(backup: &str, current: &str) -> Compat {
    match (Version::parse(backup), Version::parse(current)) {
        (Ok(b), Ok(c)) => match b.cmp(&c) {
            std::cmp::Ordering::Less => Compat::Older,
            std::cmp::Ordering::Equal => Compat::Same,
            std::cmp::Ordering::Greater => Compat::Newer,
        },
        _ => Compat::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_versions_are_ordered_numerically_not_textually() {
        assert_eq!(compare("0.3.1", "0.3.1"), Compat::Same);
        assert_eq!(compare("0.3.1", "0.4.0"), Compat::Older);
        assert_eq!(compare("0.10.0", "0.9.0"), Compat::Newer);
        assert_eq!(compare("1.0.0", "0.99.99"), Compat::Newer);
    }

    #[test]
    fn verifies_a_prerelease_ranks_below_its_release() {
        assert_eq!(compare("1.0.0-rc.1", "1.0.0"), Compat::Older);
    }

    #[test]
    fn verifies_an_unreadable_version_claims_nothing() {
        assert_eq!(compare("", "0.3.1"), Compat::Unknown);
        assert_eq!(compare("banana", "0.3.1"), Compat::Unknown);
        assert_eq!(compare("0.3.1", "banana"), Compat::Unknown);
    }
}
