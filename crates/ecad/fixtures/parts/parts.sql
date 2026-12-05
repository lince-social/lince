-- Workspace stage 113: the catalogue of the Lince parts fixture (authored for Lince, MIT).
-- Each table is one library of parts.kicad_dbl. The rights columns state, per artifact, its
-- license, whether it may be kept for local use and whether it may be passed on; NULL is not
-- stated. The resistors' configured Power column is absent on purpose (an unavailable field).
CREATE TABLE resistors(
  part_id TEXT PRIMARY KEY, value TEXT, resistance TEXT, tolerance TEXT, description TEXT,
  keywords TEXT, symbol TEXT, footprint TEXT, revision TEXT, datasheet TEXT, pin_map TEXT,
  sym_license TEXT, sym_local TEXT, sym_share TEXT, fp_license TEXT, fp_local TEXT, fp_share TEXT,
  model_license TEXT, model_local TEXT, model_share TEXT, sim_license TEXT, sim_local TEXT,
  sim_share TEXT);
CREATE TABLE diodes(
  part_id TEXT PRIMARY KEY, value TEXT, forward_voltage TEXT, vf_spread TEXT, colour TEXT,
  description TEXT, symbol TEXT, footprint TEXT, revision TEXT, datasheet TEXT, pin_map TEXT,
  sym_license TEXT, sym_local TEXT, sym_share TEXT, fp_license TEXT, fp_local TEXT, fp_share TEXT,
  model_license TEXT, model_local TEXT, model_share TEXT, sim_license TEXT, sim_local TEXT,
  sim_share TEXT);
CREATE TABLE amplifiers(
  part_id TEXT PRIMARY KEY, value TEXT, gbw TEXT, supply_max TEXT, description TEXT, symbol TEXT,
  footprint TEXT, revision TEXT, datasheet TEXT, pin_map TEXT,
  sym_license TEXT, sym_local TEXT, sym_share TEXT, fp_license TEXT, fp_local TEXT, fp_share TEXT,
  model_license TEXT, model_local TEXT, model_share TEXT, sim_license TEXT, sim_local TEXT,
  sim_share TEXT);
CREATE TABLE connectors(
  part_id TEXT PRIMARY KEY, value TEXT, pitch TEXT, description TEXT, symbol TEXT, footprint TEXT,
  revision TEXT, datasheet TEXT, pin_map TEXT,
  sym_license TEXT, sym_local TEXT, sym_share TEXT, fp_license TEXT, fp_local TEXT, fp_share TEXT,
  model_license TEXT, model_local TEXT, model_share TEXT, sim_license TEXT, sim_local TEXT,
  sim_share TEXT);

INSERT INTO resistors VALUES
 ('R-10K-0805', '10k', '10k', '1%', 'Thick-film resistor, 0805, round lands', 'resistor',
  'Lince_Passive:R', 'Lince_Round:R_0805_Round', '3', 'Lince fixture sheet R-0805 rev 3', NULL,
  'MIT', 'yes', 'yes', 'MIT', 'yes', 'yes',
  'Lince fixture model terms', 'yes', NULL, NULL, NULL, NULL),
 ('R-4K7-0805', '4k7', '4k7', '5%', 'Thick-film resistor, 0805, round lands', 'resistor',
  'Lince_Passive:R', 'Lince_Round:R_0805_Round', '3', 'Lince fixture sheet R-0805 rev 3', NULL,
  'MIT', 'yes', 'yes', 'MIT', 'yes', 'yes',
  'Lince fixture model terms', 'yes', NULL, NULL, NULL, NULL),
 ('R-100K-0805', '100k', '100k', '1%', 'Thick-film resistor, 0805, round lands', 'resistor',
  'Lince_Passive:R', 'Lince_Round:R_0805_Round', NULL, 'Lince fixture sheet R-0805 rev 3', NULL,
  'MIT', 'yes', 'yes', 'MIT', 'yes', 'yes',
  'Lince fixture model terms', 'yes', NULL, NULL, NULL, NULL);

INSERT INTO diodes VALUES
 ('LED-RED-0603', 'Red', '2.0V', '±0.2 V', 'red', 'Red LED, 0603, round lands',
  'Lince_Passive:LED', 'Lince_Round:LED_0603_Round', '1', 'Lince fixture sheet LED-0603 rev 1',
  '1=1 2=2',
  'MIT', 'yes', 'yes', 'MIT', 'yes', 'yes', 'MIT', 'yes', 'yes',
  'Lince fixture vendor-model terms', 'yes', 'no');

INSERT INTO amplifiers VALUES
 ('OPA2-DIP8', 'Dual op amp', '1MHz', '32V', 'Dual operational amplifier, DIP-8, round lands',
  'Lince_Active:OpAmp_Dual', 'Lince_Round:DIP-8_Round', '2', 'Lince fixture sheet OPA2 rev 2',
  NULL,
  'MIT', 'yes', 'yes', 'MIT', 'yes', 'yes', NULL, NULL, NULL, 'MIT', 'yes', 'yes');

INSERT INTO connectors VALUES
 ('CONN-1X02-254', 'Conn_01x02', '2.54 mm', 'Pin header, 1x02, 2.54 mm pitch',
  'Lince_Connector:Conn_01x02', 'Lince_Connector:PinHeader_1x02', '1',
  'Lince fixture sheet header rev 1', NULL,
  'MIT', 'yes', 'yes', 'MIT', 'yes', 'yes', 'MIT', 'yes', 'yes', NULL, NULL, NULL);
