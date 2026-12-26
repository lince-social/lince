#![cfg(test)]

mod runtime;

#[test]
fn four_linces_share_record_locations_during_a_map_free_transfer() {
    runtime::run(simulation::location_workflows::visibility_handoff);
}

#[test]
fn four_linces_transport_with_address_and_configurable_geographic_areas() {
    runtime::run(|| async {
        simulation::location_workflows::transport_with_address().await;
    });
}
