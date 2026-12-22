#![no_main]

use std::sync::OnceLock;

use arrolio::config_driven_pipeline::ConfigDrivenPipeline;
use arrolio::facade;
use libfuzzer_sys::fuzz_target;

fn pipeline() -> Option<&'static ConfigDrivenPipeline> {
    static PIPELINE: OnceLock<Option<ConfigDrivenPipeline>> = OnceLock::new();
    PIPELINE
        .get_or_init(|| {
            ConfigDrivenPipeline::from_sources(
                "fuzz-sample",
                include_str!("../../crates/arrolio/tests/fixtures/flavors/sample/layout_spec.yml"),
                include_str!(
                    "../../crates/arrolio/tests/fixtures/flavors/sample/adapter_rules.yml"
                ),
                include_str!("../../crates/arrolio/tests/fixtures/flavors/sample/flow_rules.yml"),
            )
            .ok()
        })
        .as_ref()
}

fuzz_target!(|data: &[u8]| {
    let Ok(xml) = std::str::from_utf8(data) else {
        return;
    };
    if let Some(pipeline) = pipeline() {
        let _ = facade::content_from_xml(xml, pipeline);
    }
});
