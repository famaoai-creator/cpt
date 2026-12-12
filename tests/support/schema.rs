//! JSON Schema validation shared by boundary and output tests.
use serde_json::Value;
use std::fs;
use std::path::Path;

/// Validate `instance` against the schema file at `schema_path`, with both the error
/// and the instance in the failure so an output regression is visible without rerunning.
pub fn validate(schema_path: &Path, instance: &Value) {
    let schema: Value = serde_json::from_str(&fs::read_to_string(schema_path).unwrap()).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    if let Err(error) = validator.validate(instance) {
        panic!("{} does not validate: {error}\ninstance: {instance}", schema_path.display());
    }
}
