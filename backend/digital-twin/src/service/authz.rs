use auth_policy_rust::authorize;

use crate::domain::identity::GatewayClaims;
use crate::domain::{Building, DomainError};

fn is_subject_in(claims: &GatewayClaims, subjects: &[&str]) -> bool {
    claims
        .payload
        .sub
        .as_deref()
        .is_some_and(|sub| subjects.contains(&sub))
}

/// Internal callers that look up any building's owners: notification routes an alert to every one.
const OWNER_RESOLVERS: &[&str] = &["system:notification-service"];

pub fn resolves_any_owner(claims: &GatewayClaims) -> bool {
    is_subject_in(claims, OWNER_RESOLVERS)
}

/// Internal callers that read any building's geometry; the edge never mints a `system:` subject.
const GEOMETRY_READERS: &[&str] = &["system:ap-simulator"];

pub fn reads_any_geometry(claims: &GatewayClaims) -> bool {
    is_subject_in(claims, GEOMETRY_READERS)
}

pub fn is_member_of(claims: &GatewayClaims, domain: &str) -> bool {
    authorize(&claims.payload, "Read", domain)
}

/// Forbidden unless the caller is a member of one of the building's domains, or reads all geometry.
pub fn require_read(claims: &GatewayClaims, building: &Building) -> Result<(), DomainError> {
    let allowed = reads_any_geometry(claims)
        || building
            .domains
            .iter()
            .any(|domain| is_member_of(claims, domain));
    allowed.then_some(()).ok_or_else(|| {
        DomainError::Forbidden("Requires membership in one of this building's domains".to_string())
    })
}

/// Forbidden unless the caller has an editing role in one of the building's domains.
pub fn require_edit(claims: &GatewayClaims, building: &Building) -> Result<(), DomainError> {
    let allowed = building
        .domains
        .iter()
        .any(|domain| authorize(&claims.payload, "Edit", domain));
    allowed.then_some(()).ok_or_else(|| {
        DomainError::Forbidden(
            "Requires an editing role in one of this building's domains".to_string(),
        )
    })
}

/// A new building may only be filed under domains the caller edits, all of them.
pub fn can_edit_every(claims: &GatewayClaims, domains: &[String]) -> bool {
    !domains.is_empty()
        && domains
            .iter()
            .all(|domain| authorize(&claims.payload, "Edit", domain))
}

pub fn filter_readable_domains_from_memberships(
    requested: &[String],
    claims: &GatewayClaims,
) -> Vec<String> {
    requested
        .iter()
        .filter(|domain| authorize(&claims.payload, "Read", domain))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::fakes::claims_with;

    #[test]
    fn is_member_of_allows_any_role_in_the_domain() {
        let claims = claims_with(vec![("eng", "standard_customer")]);
        assert!(is_member_of(&claims, "eng"));
        assert!(!is_member_of(&claims, "other"));
    }

    fn owned_by(domains: &[&str]) -> Building {
        Building {
            id: "b1".to_string(),
            name: "b1".to_string(),
            rooms: vec![],
            domains: domains.iter().map(|domain| domain.to_string()).collect(),
        }
    }

    #[test]
    fn require_edit_needs_business_staff_or_higher_in_any_of_the_buildings_domains() {
        let building = owned_by(&["other", "eng"]);
        let staff = claims_with(vec![("eng", "business_staff")]);
        assert!(require_edit(&staff, &building).is_ok());

        let customer = claims_with(vec![("eng", "standard_customer")]);
        assert!(matches!(
            require_edit(&customer, &building),
            Err(DomainError::Forbidden(_))
        ));
    }

    #[test]
    fn require_read_needs_one_shared_domain_or_the_simulator() {
        let building = owned_by(&["eng", "ops"]);
        let member = claims_with(vec![("ops", "standard_customer")]);
        assert!(require_read(&member, &building).is_ok());

        let outsider = claims_with(vec![("other", "business_admin")]);
        assert!(require_read(&outsider, &building).is_err());

        let platform_admin = claims_with(vec![("other", "admin")]);
        assert!(
            require_read(&platform_admin, &building).is_err(),
            "a platform admin is not a member of every domain"
        );

        let mut simulator = claims_with(vec![]);
        simulator.payload.sub = Some("system:ap-simulator".to_string());
        assert!(require_read(&simulator, &building).is_ok());
    }

    #[test]
    fn can_edit_every_refuses_one_foreign_domain_and_an_empty_list() {
        let staff = claims_with(vec![
            ("eng", "business_staff"),
            ("ops", "standard_customer"),
        ]);
        assert!(can_edit_every(&staff, &["eng".to_string()]));
        assert!(!can_edit_every(
            &staff,
            &["eng".to_string(), "ops".to_string()]
        ));
        assert!(!can_edit_every(&staff, &[]));
    }

    #[test]
    fn scope_to_memberships_drops_domains_the_caller_cannot_read() {
        let claims = claims_with(vec![("eng", "standard_customer")]);
        let scoped = filter_readable_domains_from_memberships(
            &["eng".to_string(), "other".to_string()],
            &claims,
        );
        assert_eq!(scoped, vec!["eng".to_string()]);
    }

    #[test]
    fn unrecognized_role_is_ignored_not_treated_as_a_wildcard_grant() {
        let claims = claims_with(vec![("eng", "some_future_role")]);
        assert!(!is_member_of(&claims, "eng"));
    }
}
