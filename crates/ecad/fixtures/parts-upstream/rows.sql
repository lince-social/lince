-- Revision 2 of the LED (Diodes/LED-RED-0603), as its source publishes it: a 2.1 V forward
-- voltage and a new datasheet. symbols/Lince_Passive.kicad_sym beside this file is the symbol
-- library of the same release: the LED's pins renamed (1 K -> CATHODE, 2 A -> ANODE, the same
-- numbers) and its Sim.Pins mapping both pins, swapped (1=A 2=K).
UPDATE diodes SET revision = '2', forward_voltage = '2.1V', datasheet = 'Lince fixture sheet LED-0603 rev 2' WHERE part_id = 'LED-RED-0603';
