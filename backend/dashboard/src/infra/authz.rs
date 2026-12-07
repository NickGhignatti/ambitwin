use auth_policy_rust::authorize;
use axum::http::StatusCode;
use claims_schema::ClaimsPayload;

use crate::infra::claims::GatewayClaims;
use crate::infra::twin::TwinDirectory;

/// `Ok` when the caller may see the building's view: Cedar `Read` on one of its domains.
/// `403` when not, `503` when digital-twin cannot say. Never allows on doubt.
pub async fn require_read(
    twin: &TwinDirectory,
    claims: &GatewayClaims,
    building_id: &str,
) -> Result<(), StatusCode> {
    require(twin, claims, building_id, "Read").await
}

/// `Ok` when the caller may change the building's view: Cedar `Edit` on one of its domains.
/// `403` when not, `503` when digital-twin cannot say. Never allows on doubt.
pub async fn require_edit(
    twin: &TwinDirectory,
    claims: &GatewayClaims,
    building_id: &str,
) -> Result<(), StatusCode> {
    require(twin, claims, building_id, "Edit").await
}

async fn require(
    twin: &TwinDirectory,
    claims: &GatewayClaims,
    building_id: &str,
    action: &str,
) -> Result<(), StatusCode> {
    let domains = twin
        .domains_of(building_id, &claims.raw)
        .await
        .map_err(|error| {
            log::error!("cannot read the domains of {building_id}: {error}");
            StatusCode::SERVICE_UNAVAILABLE
        })?;
    if is_allowed(&claims.payload, action, &domains) {
        Ok(())
    } else {
        Err(StatusCode::FORBIDDEN)
    }
}

/// Whether Cedar allows `action` on any of the building's domains.
/// An unknown building has no domains, so nobody may do anything to it.
fn is_allowed(claims: &ClaimsPayload, action: &str, building_domains: &[String]) -> bool {
    building_domains
        .iter()
        .any(|domain| authorize(claims, action, domain))
}

#[cfg(test)]
mod tests {
    use super::is_allowed;
    use claims_schema::{ClaimsPayload, Membership};

    fn claims_with(memberships: &[(&str, &str)]) -> ClaimsPayload {
        ClaimsPayload {
            sub: Some("caller".to_string()),
            memberships: memberships
                .iter()
                .map(|(domain, role)| Membership {
                    domain: domain.to_string(),
                    role: Some(role.to_string()),
                    external_id: None,
                })
                .collect(),
            ..ClaimsPayload::default()
        }
    }

    #[test]
    fn staff_of_any_one_of_the_buildings_domains_may_edit() {
        let staff = claims_with(&[("eng", "business_staff")]);
        assert!(is_allowed(
            &staff,
            "Edit",
            &["sales".to_string(), "eng".to_string()]
        ));
    }

    #[test]
    fn nobody_may_edit_a_building_with_no_domains() {
        assert!(!is_allowed(
            &claims_with(&[("eng", "business_admin")]),
            "Edit",
            &[]
        ));
    }
}
