# Make a mechanism

Open **Mechanism editor** from the Store. On **Motion**, add a support and press **Add hinged link** four times. Select the bottom link and apply a push, then choose **Play**. Dragging a moving part pulls it towards the pointer. Release it to let it swing. **Pause** keeps the current pose, **Step** advances 5 ms, and **Reset** restores the starting pose. A cross marks a fixed body. The accent colour marks the selected body and joints with a drive attached.

## Try a different model

On **Model**, paste the contents of [carriage.mechanism.json](carriage.mechanism.json) into **Mechanism JSON**. Choose **Import model** and **Play**. A 2 N force drives the 1 kg carriage to its upper limit of 0.12 m. On **Bodies**, reverse that force by entering `-2, 0, 0` and apply it. Play again. The carriage now moves towards the opposite stop.

- **Bodies** controls the centre, dimensions, density, force and surface properties. A push in N·s changes momentum once. A force in N acts every step. Fixed bodies cannot receive either. Remove listed joints before deleting a connected part.
- **Joints** connects two body IDs at a common pivot. Set the axis and optional limits relative to the starting pose. Prismatic and cylindrical travel use metres. Revolute and planar rotation use radians. Spherical limits apply to the two swing axes. Fixed joints have no travel.
- **Motion** sets gravity. The default points along negative Y. Front and side projections share the same vertical axis. Each view fits the starting geometry and keeps its scale during motion.
- **Model** copies a definition as JSON or places an independent instance. Each accepted edit resets motion and advances the revision. Import uses the supplied revision. Undo restores one previous definition. The saved workspace keeps the model. It reopens paused at the initial pose.

## Generate a model outside Lince

Use the [example](carriage.mechanism.json) and the [definition and validator](../src/mechanism.rs). The schema is `lince.mechanism/1`. The revision and IDs are positive integers. A joint refers to the two body IDs in order. Coordinates are XYZ vectors in world space at rest. Use SI units. Give every box its full dimensions and uniform density. Body and joint IDs are independent of list order. Imports accept at most 64 KiB, 64 bodies and 96 joints. An invalid import leaves the draft and the working model available for correction.

**Copy selection** creates one box for each selected workspace item, laid out in a row at 1 mm per workspace unit with 50 mm depth. From **Ailuros Project**, copy an assembly at zero travel. Each occurrence becomes an axis-aligned bounding box with an initial density of 600 kg/m³. The first is fixed. The assembly uses negative Z gravity. Nested and keyed mates require separate modeling. Both routes leave the source unchanged.

A revolute joint can carry a DC motor. The relative speed supplies back EMF. Current produces equal and opposite torques. Winding loss heats a single thermal mass with linear cooling. Temperature does not alter the winding resistance. Turning the supply to 0 V allows electrical braking. Readings describe the input to the latest 5 ms step. For inductance and load studies, use **Motor and rigid load**. Use **Ailuros Project** for circuit ports, topology, loading and transients.

The [solver tests](../tests/mechanism.rs) check the examples, units, bounds and isolation between instances.
