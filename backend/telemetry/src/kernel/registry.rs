use crate::types::error::DomainError;
use crate::types::plugin::Metric;

pub struct PluginRegistry {
    plugins: Vec<Metric>,
}

impl PluginRegistry {
    pub fn new(plugins: Vec<Metric>) -> Result<Self, String> {
        for (index, plugin) in plugins.iter().enumerate() {
            if plugins[..index].iter().any(|p| p.key() == plugin.key()) {
                return Err(format!("duplicate plugin key: {}", plugin.key()));
            }
        }
        Ok(Self { plugins })
    }

    pub fn get(&self, key: &str) -> Option<&Metric> {
        self.plugins.iter().find(|p| p.key() == key)
    }

    /// Like `get`, but an unknown key is the `NotFound` every endpoint answers with.
    pub fn require(&self, key: &str) -> Result<&Metric, DomainError> {
        self.get(key)
            .ok_or_else(|| DomainError::NotFound(format!("unknown sensor type: {key}")))
    }

    pub fn all(&self) -> &[Metric] {
        &self.plugins
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::fakes::fake_metric;

    #[test]
    fn an_empty_registry_serves_no_metrics() {
        let registry = PluginRegistry::new(vec![]).unwrap();
        assert!(registry.all().is_empty());
    }

    #[test]
    fn a_registered_plugin_is_found_by_its_key() {
        let registry = PluginRegistry::new(vec![fake_metric("temperature")]).unwrap();
        assert_eq!(registry.get("temperature").unwrap().key(), "temperature");
    }

    #[test]
    fn lookup_of_an_unknown_metric_key_returns_none() {
        let registry = PluginRegistry::new(vec![fake_metric("temperature")]).unwrap();
        assert!(registry.get("humidity").is_none());
    }

    #[test]
    fn a_registry_built_with_two_plugins_sharing_a_key_is_rejected() {
        let error =
            PluginRegistry::new(vec![fake_metric("temperature"), fake_metric("temperature")])
                .err()
                .unwrap();
        assert!(error.contains("temperature"));
    }

    #[test]
    fn every_registered_plugin_is_served() {
        let registry = PluginRegistry::new(vec![
            fake_metric("temperature"),
            fake_metric("people_count"),
        ])
        .unwrap();
        assert_eq!(registry.all().len(), 2);
    }
}
