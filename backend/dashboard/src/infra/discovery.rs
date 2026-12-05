/// Catalog sources: the value of every variable whose name ends in `_METRICS_URL`.
pub fn discover_services(variables: impl Iterator<Item = (String, String)>) -> Vec<String> {
    variables
        .filter(|(name, _)| name.ends_with("_METRICS_URL"))
        .map(|(_, url)| url)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::discover_services;

    #[test]
    fn keeps_only_values_of_names_ending_in_metrics_url() {
        let variables = [
            ("SENSOR_METRICS_URL", "http://a"),
            ("PORT", "3000"),
            ("TWIN_METRICS_URL", "http://b"),
        ]
        .map(|(name, value)| (name.to_string(), value.to_string()));
        assert_eq!(
            discover_services(variables.into_iter()),
            ["http://a", "http://b"]
        );
    }
}
