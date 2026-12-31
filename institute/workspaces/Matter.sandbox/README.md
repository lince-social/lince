# Matter

Rotate a crystal under a fixed load, then find out which difference comes from the orientation and which comes from the test setup.

In **Sand store**, search for **Matter.sandbox** and choose the **copy with a plus** icon beside **Matter**. To import the directory, choose **Sync Castle → Review a workspace folder**. Leave edit mode to use the bench.

![Matter in Lince](Preview.png)

## The mounting bracket

1. **Pin result** at 0° and 10 N. **Rotate 45°**. The directional Young’s modulus rises from about 130 GPa to 169 GPa. The beam deflects less.
2. Switch to **Load 20 N**. The comparison warns about the unmatched load. Undo the load change. **Original axis** recovers the first result.
3. Try **Isotropic control**. Pin another result and rotate again. The orientation effect disappears.

The exercise uses Lince’s [elastic tensor](../../../crates/specimen/src/properties/elastic/mod.rs) and the reference constants in [Oriented elastic properties](../../../crates/interface/src/driver/crystal_tensor.rs). The illustration magnifies the displacement. A 200 × 20 × 4 mm cantilever uses linear small-deflection bending with a point load at its tip.

## Other lengths and times

- In **Particles**, relax two particles to the Lennard-Jones minimum. Start a separate [tracer reaction](previews/particles.png) and scrub to five seconds. A and B must sum to 1,000. Use the specialist tools for orbitals, conformation and phase studies.
- In **Stress**, [change the layer order](previews/layup.png), open the interface and compare the equivalent bending stiffness. Heat the sample, release it and compare air cooling with a quench. The model uses three equal plies, two cooling time constants and a constant expansion coefficient.
- In **Duct**, halve the length. The first mode rises from 171.5 to 343 Hz. Change the bore at equal volume flow. The mode display assumes 343 m/s and two open ends without corrections. The additional studies include thermal history, photon transmission and decay.

## Keep experimenting

**Undo** and **Redo** apply to bench edits in this session. **Reset** restores this example’s starting inputs. The notebook and any Castles you added stay separate. The current page and settings travel with your saved workspace.

Open [Workspace.lingua](Workspace.lingua) to change the initial inputs or the notebook. The [desktop case](../../../crates/interface/cases/matter-workspace.case) exercises this preset from the Store.
