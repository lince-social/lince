use super::*;
use crate::silicon::technology::Kit;

pub(super) fn layout(k: &Kit, c: &Selection, site: &str) -> Result<String, String> {
    k.check()?;
    c.check()?;
    if !technology::token(site) {
        return Err("Use a plain placement site name.".into());
    }
    let r = &k.routing;
    Ok(format!(
        r#"set inputs [file dirname [info script]]
# The technology LEF also owns the placement SITE for the cell library.
read_lef -tech -library [file join $inputs tech_lef]
read_lef -library [file join $inputs cell_lef]
read_liberty [file join $inputs liberty]
read_verilog [file join $inputs netlist]
link_design lince_top
read_sdc [file join $inputs constraints]
initialize_floorplan -site {site} -utilization {util} -aspect_ratio {aspect} -core_space {space}
make_tracks
set_routing_layers -signal {first}-{last} -clock {first}-{last}
place_pins -hor_layers {h} -ver_layers {v}
add_global_connection -net {power} -inst_pattern {{.*}} -pin_pattern {{^{power}$}} -power
add_global_connection -net {ground} -inst_pattern {{.*}} -pin_pattern {{^{ground}$}} -ground
global_connect
set_voltage_domain -name CORE -power {power} -ground {ground}
define_pdn_grid -name core_grid -voltage_domains CORE -pins {{{h}}}
add_pdn_stripe -grid core_grid -layer {rail} -width {rw} -followpins
add_pdn_stripe -grid core_grid -layer {v} -width {sw} -pitch {pitch} -offset {offset}
add_pdn_stripe -grid core_grid -layer {h} -width {sw} -pitch {pitch} -offset {offset}
add_pdn_connect -grid core_grid -layers {{{rail} {v}}}
add_pdn_connect -grid core_grid -layers {{{v} {h}}}
pdngen
set_wire_rc -signal -layer {h}
set_wire_rc -clock -layer {v}
global_placement -density {density}
detailed_placement
estimate_parasitics -placement
# The reviewed clock network permits only these buffers. A balancing
# inverter would add a sink without a reviewed circuit or power model.
clock_tree_synthesis -root_buf {buf} -buf_list {buf} -dont_use_dummy_load
global_connect
detailed_placement
check_placement -verbose
set_propagated_clock [all_clocks]
global_route
detailed_route
if {{![design_is_routed]}} {{error "Required signal remains unrouted"}}
write_def route.def
write_verilog layout.v
define_process_corner -ext_model_index 0 X
extract_parasitics -ext_model_file [file join $inputs rules]
write_spef parasitics.spef
set f [open flow.rpt w]
puts $f "lince_top routed"
puts $f "violations [detailed_route_num_drvs]"
close $f
"#,
        util = c.utilization_percent,
        aspect = c.aspect,
        space = r.core_space_um,
        first = r.first,
        last = r.last,
        h = r.horizontal,
        v = r.vertical,
        power = r.power,
        ground = r.ground,
        rail = r.rail,
        rw = r.rail_width_um,
        sw = r.strap_width_um,
        pitch = r.strap_pitch_um,
        offset = r.strap_offset_um,
        density = (f64::from(c.utilization_percent) + 10.) / 100.,
        buf = r.clock_buffer
    ))
}

pub(super) fn timing(corner: &str) -> Result<String, String> {
    campaign::name(corner)?;
    Ok(format!(
        r#"set inputs [file dirname [info script]]
read_liberty [file join $inputs liberty]
read_verilog [file join $inputs netlist]
link_design lince_top
read_sdc [file join $inputs constraints]
read_spef [file join $inputs spef]
set_propagated_clock [all_clocks]
set ndata [llength [all_inputs -no_clocks]]
set nresult [llength [get_ports result*]]
set ncore [llength [get_clocks core]]
if {{$ndata != 16 || $nresult != 8 || $ncore != 1}} {{
    set names {{}}
    foreach port [all_inputs -no_clocks] {{lappend names [get_name $port]}}
    error "Expected 16 data inputs, 8 result ports and 1 core clock. Read $ndata, $nresult, $ncore. Input names $names"
}}
set f [open timing.rpt w]
puts $f "corner {corner}"
close $f
check_setup -verbose >> timing.rpt
set f [open timing.rpt a]
puts $f "setup paths"
close $f
report_checks -path_delay max -group_path_count 128 -endpoint_path_count 1 -digits 8 -format full_clock_expanded -no_line_splits >> timing.rpt
set f [open timing.rpt a]
puts $f "hold paths"
close $f
report_checks -path_delay min -group_path_count 128 -endpoint_path_count 1 -digits 8 -format full_clock_expanded -no_line_splits >> timing.rpt
"#
    ))
}
