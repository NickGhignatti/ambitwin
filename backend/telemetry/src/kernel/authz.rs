use cedar_policy::{
    Authorizer, Context, Decision, Entities, Entity, EntityId, EntityTypeName, EntityUid,
    PolicySet, Request, RestrictedExpression, Schema,
};
use std::collections::{HashMap, HashSet};
use std::str::FromStr;
use std::sync::LazyLock;

use crate::types::identity::GatewayClaims;

static ROLE_WEIGHTS: LazyLock<HashMap<String, i64>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../libs/auth-contracts/roles.json"))
        .expect("roles.json parses")
});

static SCHEMA: LazyLock<Schema> = LazyLock::new(|| {
    let (schema, _warnings) =
        Schema::from_cedarschema_str(include_str!("../../../libs/auth-policy/schema.cedarschema"))
            .expect("cedar schema parses");
    schema
});

static POLICIES: LazyLock<PolicySet> = LazyLock::new(|| {
    PolicySet::from_str(include_str!("../../../libs/auth-policy/policy.cedar"))
        .expect("cedar policy parses")
});

/// Whether the caller may read the domain: Cedar `Read`, which any known role passes.
pub fn is_member_of(claims: &GatewayClaims, domain: &str) -> bool {
    authorize(claims, "Read", domain, None)
}

/// Whether the caller may change a building: Cedar `Edit` on any of its domains.
pub fn can_edit_domains(claims: &GatewayClaims, building_domains: &[String]) -> bool {
    building_domains
        .iter()
        .any(|domain| authorize(claims, "Edit", domain, None))
}

/// Asks the shared Cedar policy whether the caller may do `action` on `domain`.
/// `required_weight` fills the policy's `requiredWeight` context; a request that cannot be
/// built is a denial.
pub fn authorize(
    claims: &GatewayClaims,
    action: &str,
    domain: &str,
    required_weight: Option<i64>,
) -> bool {
    let principal_uid = euid("Account", "caller");
    let resource_uid = euid("Resource", domain);
    let entities = Entities::from_entities(
        [
            account_entity(principal_uid.clone(), claims),
            resource_entity(resource_uid.clone(), domain),
        ],
        Some(&SCHEMA),
    );
    let context = match required_weight {
        Some(weight) => Context::from_pairs([(
            "requiredWeight".to_string(),
            RestrictedExpression::new_long(weight),
        )]),
        None => Ok(Context::empty()),
    };
    let context = match context {
        Ok(context) => context,
        Err(error) => return deny(&error),
    };
    let request = Request::new(
        principal_uid,
        euid("Action", action),
        resource_uid,
        context,
        Some(&SCHEMA),
    );
    match (entities, request) {
        (Ok(entities), Ok(request)) => {
            Authorizer::new()
                .is_authorized(&request, &POLICIES, &entities)
                .decision()
                == Decision::Allow
        }
        (Err(error), _) => deny(&error),
        (_, Err(error)) => deny(&error),
    }
}

fn deny(error: &dyn std::fmt::Display) -> bool {
    log::error!("cedar request build failed: {error}");
    false
}

fn euid(type_name: &str, id: &str) -> EntityUid {
    EntityUid::from_type_name_and_id(
        EntityTypeName::from_str(type_name).expect("static entity type name is valid"),
        EntityId::new(id),
    )
}

fn set_expr(values: HashSet<String>) -> RestrictedExpression {
    RestrictedExpression::new_set(values.into_iter().map(RestrictedExpression::new_string))
}

// the schema requires every attribute, so all four role sets are built even though Edit reads one
fn account_entity(uid: EntityUid, claims: &GatewayClaims) -> Entity {
    let weight_of = |role: &str| *ROLE_WEIGHTS.get(role).unwrap_or(&i64::MAX);
    let tiers = [
        ("domainsAsStandardCustomer", 0),
        ("domainsAsBusinessStaff", weight_of("business_staff")),
        ("domainsAsBusinessAdmin", weight_of("business_admin")),
        ("domainsAsAdmin", weight_of("admin")),
    ];
    let mut domains_by_tier: Vec<HashSet<String>> = vec![HashSet::new(); tiers.len()];
    let mut max_weight: i64 = 0;

    for membership in &claims.payload.memberships {
        let Some(weight) = membership
            .role
            .as_deref()
            .and_then(|role| ROLE_WEIGHTS.get(role))
        else {
            continue;
        };
        max_weight = max_weight.max(*weight);
        for (tier, (_, threshold)) in tiers.iter().enumerate() {
            if weight >= threshold {
                domains_by_tier[tier].insert(membership.domain.clone());
            }
        }
    }

    let mut attributes: HashMap<String, RestrictedExpression> = tiers
        .iter()
        .zip(domains_by_tier)
        .map(|((name, _), domains)| (name.to_string(), set_expr(domains)))
        .collect();
    attributes.insert(
        "maxRoleWeight".to_string(),
        RestrictedExpression::new_long(max_weight),
    );
    Entity::new(uid, attributes, HashSet::new()).expect("account entity attrs match schema")
}

fn resource_entity(uid: EntityUid, domain: &str) -> Entity {
    let attributes = HashMap::from([(
        "domain".to_string(),
        RestrictedExpression::new_string(domain.to_string()),
    )]);
    Entity::new(uid, attributes, HashSet::new()).expect("resource entity attrs match schema")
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
