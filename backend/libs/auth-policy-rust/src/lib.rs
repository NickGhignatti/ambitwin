//! Rust binding of the shared Cedar bundle in `backend/libs/auth-policy`: one copy of the
//! glue that turns a caller's claims into a Cedar question, for every Rust service.

use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::str::FromStr;
use std::sync::LazyLock;

use cedar_policy::{
    Authorizer, Context, Decision, Entities, Entity, EntityId, EntityTypeName, EntityUid,
    PolicySet, Request, RestrictedExpression, Schema,
};
use claims_schema::ClaimsPayload;

static ROLE_WEIGHTS: LazyLock<HashMap<String, i64>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../auth-contracts/roles.json"))
        .expect("roles.json parses")
});

static SCHEMA: LazyLock<Schema> = LazyLock::new(|| {
    let (schema, _warnings) =
        Schema::from_cedarschema_str(include_str!("../../auth-policy/schema.cedarschema"))
            .expect("cedar schema parses");
    schema
});

static POLICIES: LazyLock<PolicySet> = LazyLock::new(|| {
    PolicySet::from_str(include_str!("../../auth-policy/policy.cedar"))
        .expect("cedar policy parses")
});

/// Whether the shared Cedar policy lets the caller do `action` (`Read`, `Edit`, ...) on `domain`.
///
/// Sends an empty context, so an action whose schema needs one (`ModelOverride`) is denied.
/// A request Cedar cannot build is logged and denied, never allowed.
pub fn authorize(claims: &ClaimsPayload, action: &str, domain: &str) -> bool {
    decide(claims, action, domain).unwrap_or_else(|error| {
        log::error!("cedar request not built: {error}");
        false
    })
}

fn decide(claims: &ClaimsPayload, action: &str, domain: &str) -> Result<bool, Box<dyn Error>> {
    let principal = entity_uid("Account", "caller");
    let resource = entity_uid("Resource", domain);
    let entities = Entities::from_entities(
        [
            account_entity(principal.clone(), claims),
            resource_entity(resource.clone(), domain),
        ],
        Some(&SCHEMA),
    )?;
    let request = Request::new(
        principal,
        entity_uid("Action", action),
        resource,
        Context::empty(),
        Some(&SCHEMA),
    )?;
    let response = Authorizer::new().is_authorized(&request, &POLICIES, &entities);
    Ok(response.decision() == Decision::Allow)
}

fn entity_uid(type_name: &str, id: &str) -> EntityUid {
    EntityUid::from_type_name_and_id(
        EntityTypeName::from_str(type_name).expect("static entity type name is valid"),
        EntityId::new(id),
    )
}

fn string_set(values: HashSet<String>) -> RestrictedExpression {
    RestrictedExpression::new_set(values.into_iter().map(RestrictedExpression::new_string))
}

// cedar cannot weigh roles: memberships become one domain set per tier; an unknown role joins none
fn account_entity(uid: EntityUid, claims: &ClaimsPayload) -> Entity {
    let weight_of = |role: &str| *ROLE_WEIGHTS.get(role).unwrap_or(&i64::MAX);
    let tiers = [
        ("domainsAsStandardCustomer", 0),
        ("domainsAsBusinessStaff", weight_of("business_staff")),
        ("domainsAsBusinessAdmin", weight_of("business_admin")),
    ];
    let mut domains_by_tier: Vec<HashSet<String>> = vec![HashSet::new(); tiers.len()];
    let mut max_weight: i64 = 0;

    for membership in &claims.memberships {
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
        .map(|((name, _), domains)| (name.to_string(), string_set(domains)))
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
    use super::authorize;
    use claims_schema::{ClaimsPayload, Membership};
    use serde_json::Value;

    fn claims_from(case: &Value) -> ClaimsPayload {
        let memberships = case["memberships"]
            .as_array()
            .expect("memberships is a list")
            .iter()
            .map(|membership| Membership {
                domain: membership["domain"].as_str().expect("domain").to_string(),
                role: membership["role"].as_str().map(str::to_string),
                external_id: None,
            })
            .collect();
        ClaimsPayload {
            sub: Some("caller".to_string()),
            memberships,
            ..ClaimsPayload::default()
        }
    }

    // context cases (ModelOverride) are agent's: no rust service asks them
    #[test]
    fn every_golden_case_without_context_decides_as_in_go_and_python() {
        let fixture: Value =
            serde_json::from_str(include_str!("../../auth-policy/fixtures/conformance.json"))
                .expect("fixture parses");
        let cases: Vec<&Value> = fixture["cases"]
            .as_array()
            .expect("cases is a list")
            .iter()
            .filter(|case| case.get("context").is_none())
            .collect();
        assert!(cases.len() > 10, "fixture lost its cases");

        for case in cases {
            let allowed = authorize(
                &claims_from(case),
                case["action"].as_str().expect("action"),
                case["domain"].as_str().expect("domain"),
            );
            assert_eq!(
                if allowed { "allow" } else { "deny" },
                case["expected"],
                "{}",
                case["name"]
            );
        }
    }
}
