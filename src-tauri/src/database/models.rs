#[derive(Debug, Clone, PartialEq)]
pub struct CapabilityRecord {
    pub id: String,
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ApplicationRecord {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub is_system: bool,
    pub is_free: bool,
    pub is_local: bool,
}
