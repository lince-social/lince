# Ailuros

A target passes the sensor. The switch responds, but the lamp stays dark. Fix the circuit, route the board, fit its cover and use the same signal to stop a two-wheel rover.

In **Sand store**, search for **Ailuros.sandbox** and choose **Review Ailuros.sandbox → Create private copy**. If you already have the folder, open **Sync Castle → Review a workspace folder**, select this directory and choose **Open → Create private copy**. Leave edit mode to use the bench. The guide and editable repair log sit to its right.

![A repaired sensor lamp and the measured pulse in Lince](Preview.png)

## Follow the current

1. Choose **Pass target**. At 61 ms the gate reads about 4.92 V. The lamp reads 0.00 mA. The yellow lead ends on an unused row. [See the open return](previews/open-return.png).
2. Choose **Move jumper**, or select the picture. The lead reaches the blue return rail. The lamp lights and the amber trace rises to 49.90 mA. The cyan gate trace stays the same.
3. Choose **Unplug supply**. Both traces fall to zero. Restore power and select **200 Ω**. The same pulse now delivers 24.98 mA. Write both currents in the log.
4. Scrub across the rising edge. The capacitor charges before the switch closes. Choose **End** to see the lamp go dark after the pulse. **Replay** slows the 180 ms capture. The time in the readout is simulated time.

The controls recalculate the whole capture. **Clear target** shows a run without a crossing. **Undo** and **Redo** step through bench edits in the current session. **Reset bench** restores the original fault and all bench settings. It leaves the log and separate tools alone.

## Three faults to find before issuing a board

| Try it | What to check |
| --- | --- |
| **Board → Rip up DRIVE** | The drive path opens. Return to the sensor and test it. Route the top trace, place the via and route the bottom trace to recover the connection to J2. |
| **Bridge power rails** | Copper checks flag a connection between VCC and GND. Remove the bridge. |
| **Swap driver → Run acceptance** | The replacement fits U1 but exchanges supply and stimulus on pads 11 and 13. [Inspect the failing pins](previews/pinout.png). Keep the fault for another builder or choose **Restore driver**. |

**Run acceptance** checks the current setup. It checks the copper, pin assignment, supply and return, drives a target pulse, tests release and the open return, and checks the cover. It also reopens the movement module and compares the fabrication output with the board. After a change, run the checks again. An absent target in the displayed capture does not disable the test pulse.

## Make the cover fit

Open **Cover**. The 30 × 14 mm controller sits under a two-bend channel. Try **4 mm** flanges with **R2** bends. [J2 overlaps the roof by 2 mm](previews/blocked.png). Acceptance on **Board** now fails even with a working circuit. Return to **8 mm** to get 2 mm of clearance. [Compare the section with the flat pattern](previews/cover.png).

The blank uses 1 mm stock, two 90° bends and a K factor of 0.4. The board top is 3 mm above the base and the connector adds 5 mm. The exercise requires 1 mm of clearance. **Edit pattern** and **Issue drawing** place independently editable copies of the current pattern and length dimension alongside the bench. Zoom out to find them. Edits there stay in those copies.

## Stop the rover

**Rover** runs a new crossing at one second. The motors have their own drive supply. Lamp current commands the brake. The motor solver advances at 10 ms intervals and the readout counts travel until speed falls below 0.01 m/s.

- With the jumper repaired and a dry floor, the brake command arrives at 1,010 ms. The rover keeps moving after the command.
- Choose **Left**, **Wet floor** and **Delay sensor**. Compare the cyan path with the grey wheel estimate. The extra 300 ms delays the brake command to 1,310 ms. The rover travels another 0.412 m after braking starts. [See the delayed stop](previews/rover.png).
- Move the jumper off the return rail and repeat. With no lamp current, the backup cuts drive at 2,000 ms.
- **Load cargo** doubles the load inertia on both shafts. Watch winding current and energy lost as heat. Heat is in joules. The model has no temperature sensor.

## Give a second builder a fault

1. With the jumper repaired, choose **Board → Swap driver → Export for diagnosis**. Copy the temporary `.sandbox` folder shown on the bench somewhere durable before system cleanup. Send the entire folder.
2. The recipient opens **Sync Castle → Review a workspace folder**, selects the folder and chooses **Open → Create private copy**. The original folder can now be removed.
3. In the new copy, choose **Board → Run acceptance**. Compare the failure with `U1.csv` in the exported folder. Pad 11 needs VCC and pad 13 needs STIM. The fitted part reverses them.
4. Choose **Restore driver → Run acceptance**. Check the pulse current and J2 clearance, then choose **Export repair kit**. Copy this second temporary folder somewhere durable too.

**Export repair kit** reruns acceptance and stops on failure. Both exports include the editable bench settings, a fresh guide and blank log, board data, board and cover images, sheet recipe, U1 pin comparison and a CSV of a target pass. A passing kit adds a dimensioned SVG, movement module, acceptance report, Gerber layers, drills, electrical test data, parts and placement files. The exports omit your personal notes, added Castles and edit history.

These are simulated classroom designs. The clearance check covers J2 in a section through the channel. The fabrication comparison checks agreement with the example board. Neither check qualifies physical hardware for production.

## Other experiments

Open **Instruments** to try a separate experiment. Each starts with its own example input and runs independently of the lamp.

| Instrument | First experiment |
| --- | --- |
| I²C | **Capture 0x48** and check the ACK. Try **Capture 0x49** for a NACK. **Remove SDA pull-up** to see what happens when SDA cannot go high. |
| AVR GPIO | **Assemble and run** the sample. Find the pin changes before the processor reaches BREAK at cycle 8. |
| HDL part | **Evaluate netlist** and check the output on the rising clock edge. Then **Exercise contention** to see what happens when two outputs disagree. |
| AC response | **Run sweep**, double the resistance and compare the gain and phase at the same frequency. |
| RF network | **Measure two-port** and compare reflection and transmission at both ends of the frequency range. |
| Saved audio circuit | **Filter WAV** with the reference input. Inspect the first output samples, then repeat with a different capacitance. |

**Workshop** adds native Castles to the workspace. Use **Ailuros Project** for the component library, schematic, protoboard, firmware, project revisions and portable `.ailuros` files. Start a new project, choose **Place in Workspace**, then **Use simpler behavior → Fill to 256 lamps**. Enter **17** in **Copy number**, choose **Select copy** and cut its power. The rest keep time. The dimensioned solid, CAD-bound hatch, motor bench and mechanism editor open as independent exercises.

## Change the preset

Edit the bench configuration in [Workspace.lingua](Workspace.lingua) and import another copy. Power, jumper, target, bridge, reversed pinout and cargo are switches. Load accepts 50–400 Ω, DRIVE takes zero to three route segments, steering accepts −40 to +40 percent, sensor delay accepts 0–400 ms and traction accepts 50–100 percent. Flange length accepts 4–12 mm and inside radius accepts 1–3 mm. All sample inputs are local. No board, credentials, network service or external data are required.

The example uses Lince’s [B43 fixture](../../../crates/ecad/tests/fixtures/b43.json), [powered lamp](../../../crates/ecad/src/powered.rs), [sheet-metal model](../../../crates/world/src/sheet_metal.rs), [motor solver](../../../crates/network-solver/src/motor.rs) and [rolling base](../../../crates/dynamics/src/jointed/study.rs). The [import and repair](../../../crates/interface/cases/ailuros-sandbox.case) and [reopen and stopping](../../../crates/interface/cases/ailuros-sandbox-reopen.case) cases exercise the workspace through the desktop.
