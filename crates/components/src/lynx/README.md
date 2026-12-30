# Lynx

Open **Lynx** from the Sands section of the store. Scroll over the animal or use the turn buttons to change the viewing angle. Pause holds the pose while you turn. Click the lynx to swat. **Rest** lowers the animal and a second press gets it back up. **Sequence** plays the full sequence from the current pose.

## Editing the model

Open `lynx.blend` in Blender 5.3. The file opens on a walking pose. The armature uses metres, Z up and −Y forward. Toggle overlays to see the rig. In the Nonlinear Animation editor, select a strip and press Tab to edit its action. The seven timeline markers set the clip boundaries.

| First frame | Motion |
| --- | --- |
| 1 | Idle |
| 73 | Walk |
| 145 | Swat |
| 169 | Jump |
| 201 | Lie down |
| 237 | Rest |
| 309 | Get up |

The body mesh includes the volume of the winter coat. The **Groom** collection carries short, overlapping groups of hair. In Material Preview the **Coverage** attribute fades their tips. Keep the roots close to the skin when shaping the silhouette. In Cycles the **Winter undercoat** modifier generates six tapered fibers per guide. Change **Density** to adjust the render cost without changing the Sand.

Use **Portrait** for the opening pose and **Full motion** to frame the jump. The facial markings use the supplied Canada lynx photo as a pigment reference. The scene has no external texture dependencies.

## Updating the Sand

Run the exporter from the repository root after saving the scene.

```sh
blender -b crates/components/src/lynx/lynx.blend --python-exit-code 1 -P crates/components/src/lynx/export.py
```

Commit the updated `lynx.bin` with the scene. It contains poses and surface samples. Lince skins the body and individual guard hairs at runtime. The Sand uses a lighter coat than the Cycles render. Its stream stops drawing while hidden and can redraw a paused frame from another direction.

`render.rs` and the Blender materials use the same angular color ramp. The optical path is twice the film thickness (550 nm) times the square root of the refractive index squared (1.45²) minus one plus the squared view cosine. Only darker fibers pick up the violet band. It peaks when the viewer is about 57° from the coat normal and fades back to black on either side. Lighting and elapsed time do not drive its hue.

The **Fine winter coat** node group passes the skinned guide normals to the render hairs as **Coat normal**. This keeps the glint together as the shoulder rolls. **Camera only** keeps the glint from tinting nearby white hairs through indirect light. To check the effect, pause on a walking pose and turn the view through the side of the face, shoulder and tail.

## Interaction with the workspace

The current clips play in place. To move through a room, drive the root from world navigation with a quadruped footprint and match the walk rate to distance traveled. For a physical paw strike, sweep a small collider from the previous position of `forepaw_L` to the current one around the strike marker and apply a single impulse to the contacted body. Takeoff and landing markers are available on the jump action. The Sand currently sends no impulses or movement commands to other items.
