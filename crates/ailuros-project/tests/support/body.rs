/// The body's description: power in, temperature and the trip flag out, capacity and the event
/// time as parameters.
pub fn description(get_and_set: bool, serialize: bool) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<fmiModelDescription fmiVersion="3.0" modelName="InsulatedBody"
                     instantiationToken="{{lince-insulated-body-1}}" version="1">
  <CoSimulation modelIdentifier="insulated_body"
                canGetAndSetFMUState="{get_and_set}"
                canSerializeFMUState="{serialize}"
                canHandleVariableCommunicationStepSize="true"/>
  <UnitDefinitions>
    <Unit name="W"><BaseUnit kg="1" m="2" s="-3"/></Unit>
    <Unit name="V"><BaseUnit kg="1" m="2" s="-3" A="-1"/></Unit>
    <Unit name="K"><BaseUnit K="1"/></Unit>
    <Unit name="J/K"><BaseUnit kg="1" m="2" s="-2" K="-1"/></Unit>
    <Unit name="s"><BaseUnit s="1"/></Unit>
  </UnitDefinitions>
  <ModelVariables>
    <Float64 name="time" valueReference="0" causality="independent" variability="continuous"
             unit="s"/>
    <Float64 name="dissipation" valueReference="1" causality="input" variability="continuous"
             unit="W" start="0"/>
    <Float64 name="temperature" valueReference="2" causality="output" variability="continuous"
             unit="K" initial="exact" start="300"/>
    <Float64 name="capacity" valueReference="3" causality="parameter" variability="fixed"
             unit="J/K" start="10"/>
    <Float64 name="event_time" valueReference="4" causality="parameter" variability="fixed"
             unit="s" start="-1"/>
    <Float64 name="tripped" valueReference="6" causality="output" variability="discrete"
             initial="exact" start="0"/>
  </ModelVariables>
  <ModelStructure>
    <Output valueReference="2" dependencies=""/>
    <Output valueReference="6" dependencies=""/>
  </ModelStructure>
</fmiModelDescription>"#
    )
}

pub fn pack(entries: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write;
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        writer
            .start_file(*name, zip::write::SimpleFileOptions::default()
                .last_modified_time(zip::DateTime::from_date_and_time(2026, 1, 1, 0, 0, 0).unwrap()))
            .unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap().into_inner()
}
