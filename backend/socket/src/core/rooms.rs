pub fn room_for_building(building_id: &str) -> String {
    format!("building:{building_id}")
}

pub fn room_for_domain(domain_name: &str) -> String {
    format!("domain:{domain_name}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn building_room_is_prefixed_with_building() {
        assert_eq!(room_for_building("b1"), "building:b1");
    }

    #[test]
    fn domain_room_is_prefixed_with_domain() {
        assert_eq!(room_for_domain("acme"), "domain:acme");
    }
}
