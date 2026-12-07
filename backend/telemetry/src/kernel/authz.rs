use auth_policy_rust::authorize;

use crate::types::identity::GatewayClaims;

/// Whether the caller may read the domain: Cedar `Read`, which any known role passes.
pub fn is_member_of(claims: &GatewayClaims, domain: &str) -> bool {
    authorize(&claims.payload, "Read", domain)
}

/// Whether the caller may change a building: Cedar `Edit` on any of its domains.
pub fn can_edit_domains(claims: &GatewayClaims, building_domains: &[String]) -> bool {
    building_domains
        .iter()
        .any(|domain| authorize(&claims.payload, "Edit", domain))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::identity::{ClaimsPayload, Membership};

    fn claims_with(memberships: Vec<(&str, &str)>) -> GatewayClaims {
        GatewayClaims {
            payload: ClaimsPayload {
                sub: Some("u1".to_string()),
                memberships: memberships
                    .into_iter()
                    .map(|(domain, role)| Membership {
                        domain: domain.to_string(),
                        role: Some(role.to_string()),
                        external_id: None,
                    })
                    .collect(),
                ..ClaimsPayload::default()
            },
            raw: "raw".to_string(),
        }
    }

    #[test]
    fn is_member_of_allows_any_role_in_the_domain() {
        let claims = claims_with(vec![("eng", "standard_customer")]);
        assert!(is_member_of(&claims, "eng"));
        assert!(!is_member_of(&claims, "other"));
    }

    #[test]
    fn can_edit_domains_requires_business_staff_or_higher() {
        let staff = claims_with(vec![("eng", "business_staff")]);
        assert!(can_edit_domains(&staff, &["eng".to_string()]));

        let customer = claims_with(vec![("eng", "standard_customer")]);
        assert!(!can_edit_domains(&customer, &["eng".to_string()]));
    }

    #[test]
    fn can_edit_domains_checks_any_of_the_buildings_domains() {
        let claims = claims_with(vec![("eng", "business_admin")]);
        assert!(can_edit_domains(
            &claims,
            &["other".to_string(), "eng".to_string()]
        ));
    }

    #[test]
    fn unrecognized_role_is_ignored_not_treated_as_a_wildcard_grant() {
        let claims = claims_with(vec![("eng", "some_future_role")]);
        assert!(!is_member_of(&claims, "eng"));
    }
}
