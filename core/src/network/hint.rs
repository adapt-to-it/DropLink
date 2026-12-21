use serde::Deserialize;

#[derive(Debug, Clone, Deserialize, PartialEq, Default)]
pub struct NetworkHint {
    pub local_ip:        Option<String>,
    pub local_ipv6:      Option<String>,
    pub ssid:            Option<String>,
    pub bssid:           Option<String>,
    pub interface_name:  Option<String>,
    pub connection_type: Option<String>,
    pub interface_types: Option<Vec<String>>,
    pub status:          Option<String>,
    #[serde(default = "default_source")]
    pub source:          String,
}

fn default_source() -> String { "unknown".to_string() }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_minimal_hint() {
        let json = r#"{"local_ip": "10.0.0.5", "source": "nwpath"}"#;
        let hint: NetworkHint = serde_json::from_str(json).unwrap();
        assert_eq!(hint.local_ip.as_deref(), Some("10.0.0.5"));
        assert_eq!(hint.source, "nwpath");
    }

    #[test]
    fn test_parse_empty_hint() {
        let hint: NetworkHint = serde_json::from_str("{}").unwrap();
        assert_eq!(hint.source, "unknown");
        assert!(hint.local_ip.is_none());
    }
}
