# Lynx

Open **Lynx** in Sands. Use **Style** to choose White, Ghost or Black. Scroll over the animal to turn the camera. **Pause** holds the exact pose while you change style or view. Click the animal to open Fiote Castle beside it. Use **Swat** to strike. **Stand**, **Sit** and **Lie down** lead to held poses. A new instruction waits for a safe footfall or the end of a transition. **Sequence** plays the animation study once.

The lighter and darker of `SandBackground` and `SandInk` supply the two coat colors. `Accent` supplies White’s eyes and Ghost’s hue. White keeps light whiskers. Ghost has 10% base opacity, light eyes and no ground shadow. A mind action reverses the eye color. Style is saved in `lynx.style`. Automatic detail changes with display size and intentional zoom. A turn or a paw strike uses the same triangle list at a fixed detail level.

### Meet a Fiote

Follow [Desk’s walkthrough](../../../../institute/workspaces/Desk.sandbox/README.md#talk-to-the-lynx) or open **Thread menu → Manifest Lynx** from a conversation in Fiote Castle. The linked Lynx shows the Fiote’s name with a shortcut back to the thread. **Disconnect** drops the link and stops its microphone. **Read replies** uses local speech for new, finished messages from the chosen Fiote. **Listen here** and **Listen across Lince** use the addressed voice assistant. A new session always starts with the microphone off.

The compact `lynx.window` layout shows the animal against the mountains and hides the movement controls. [Desk.sandbox](../../../../institute/workspaces/Desk.sandbox/Workspace.lingua) starts with this layout, Quiet behavior and a seated pose. Private Fiote and thread identifiers stay in the user’s own copy. A shared publication carries only the style.

## Behavior

| Preset | What the lynx does |
| --- | --- |
| Home | Stays close to its original placement. Occasionally takes a perimeter walk or plays. Returns to that range after roaming. |
| Roam | Uses the same habits without a home boundary. |
| Quiet | Alternates sitting and lying down in place, with occasional glances. |
| Static | Holds the chosen pose. Pose buttons select a still. The renderer sleeps until a change of view, style, pose or visibility. |
| Directed | Waits for manual or authorized Geist commands. There is no autonomous decision timer. |

The Sand saves a JSON profile under `lynx.behavior`. The shared [controller](behavior.rs) and [walk planner](gait.rs) use the same rules in Lince and the browser. [The studio](../../../interface/src/lynx/animation.rs) shares one worker between visible lynxes. Each one has its own clock and random stream. Hidden views suspend playback. Settled animals wake for their next glance, decision or input.

```json
{
  "mode": "home", "pose": "stand", "radius": 3.8,
  "hold_seconds": [45, 150], "glance_seconds": [8, 32],
  "weights": [90, 7, 3], "paw": true, "mind": true,
  "objects": [[-0.09, -0.716]]
}
```

The three weights are percentages per decision. By default 90% stay in place, sometimes changing posture, 7% walk and 3% play. Disabled play falls back to staying put. Each hold is sampled separately. Sitting lasts 1.36 times the base interval and lying lasts 2.25 times as long. A glance or blink leaves the hold running. Objects are local to the Sand. Give up to four initial positions in metres, at least 20 cm apart, between 0.65 and 12 m from home. Use an empty array to remove them. Their order determines the amber, jade, iris and rose indices. The lynx starts at the origin facing negative Y. A swat can hit a ball within reach. A paw pull scoops the ball back. A mind pull guides it around the animal. The home boundary limits the lynx. A hard push can send an object beyond that boundary. Use a mind pull to bring it back or select Roam. Sequence shows the authored clips without play objects.

### Geist and Fiote control

The local `lynx` owner exposes discovery, a `state` read, a partial `configure` operation and an `act` operation. Use version 1 and the placement UID as the subject. `state` includes the rules, pose or transition, pending command, position, heading, glance, next decision, object positions and contact. Use the [rule template](../../../interface/src/lynx/fiote.json) with the operator's chosen placement and Fiote identity. The operator selects **Directed**, replaces `LYNX` with that UID and `THREAD` with the allowed Fiote ID, installs the draft and enables the resulting binding. An approved Fiote with the Geist tool can then invoke the binding with a fresh ticket.

| Event | Effect |
| --- | --- |
| `{}` | Read the current state |
| `{"action":"lie"}` | Settle and stay down |
| `{"action":"look_left"}` | Glance left and return to the held pose |
| `{"target":[2,-1]}` | Walk to a point 0.5 to 11.5 m away from a settled pose |
| `{"action":"push"}` | Walk into reach if needed, then bat the nearest object |
| `{"action":"mind_pull","object":1}` | Lift and draw the second object closer |

The binding controls this animal and its play objects. It gives no general desktop control. Changing out of Directed stops Fiote access. A preview expires if the placement or its instructions change. Use the **Geist focused verification** workflow with lanes `["lynx"]` for the owner and Fiote checks.

## Low-poly project

The Sand and the [offline viewer](viewer/README.md) share [facets.bin](facets.bin). The editable [Blender project](lynx_facets.blend) has three scenes using the same mesh, 74-bone armature, eyelid shape key and NLA track. Choose Material Preview or Rendered for translucent Ghost. Playback opens inside a preview range of ten strides at frames 507–796. Clear the preview range with Alt P over the Timeline to see all 856 frames including the entrance and stop at 451–856.

[Motion.py](facets/Motion.py) sets the stride durations, distances and per-paw contact offsets. Modify `main_line` for shoulder and trunk movement, attention shifts, ears or tail. Change `trace` for touchdown, wrist rotation, toe roll and clearance. The solver places each support paw against the moving ground before smoothing the swing. The walk action stores distance in metres and contact times in frames. The cycle covers 8.677 m in 290 frames at 24 fps. All styles share the same performance.

Run these commands from the repository root with Blender 5.3.1. Use a new destination for each Blender save. Export the existing project directly to preserve manual edits.

```sh
lynx=crates/components/src/lynx
out=target/lynx/facets
mkdir -p "$out"
blender -b "$lynx/lynx_facets.blend" --python-exit-code 1 -P "$lynx/facets/Bake.py" -- "$out/facets.bin"
```

To regenerate the actions after changing the motion source, start with the tracked project. This replaces the NLA performance and blink curves in the new copy.

```sh
blender -b "$lynx/lynx_facets.blend" --python-exit-code 1 -P "$lynx/facets/Animate.py" -- "$out/animated.blend"
blender -b "$out/animated.blend" --python-exit-code 1 -P "$lynx/facets/Bake.py" -- "$out/facets.bin"
```

To recreate the base mesh and the actions together, use the archived V4 body once.

```sh
archive="${LYNX_REALISTIC:-$HOME/git/lynx-realistic}"
blender -b --factory-startup --python-exit-code 1 -P "$lynx/facets/Facets.py" -- "$archive/lynx_v4.blend" "$out/fresh.blend"
```

Copy the chosen project and its matching bake into this directory together. The manual **Lynx studio → facets** check replays the saved and regenerated projects, measures vertex error against Blender, checks contact and loop continuity, and times the optimized Rust renderer. It uses the tracked low-poly project without the archive.

The compact file stores three indexed meshes. Their 16-byte vertices hold position, four joint indices and weights, and eyelid offsets. Reduction protects the ears, cheek planes, muzzle and eyes and reprojects the lids onto each smaller face. Only 69 joints contribute to playback. The exporter fits sparse cubic curves and packs differences in groups of eight keys. The Sand shares one decoded model and reuses each view's pose and depth buffers. The browser keeps the meshes on the GPU and uploads 69 joint transforms when the pose changes. Both interpolate between the Blender frames.

## Building the Taiga scene

The realistic scenes live in a separate archive at `$HOME/git/lynx-realistic`. Set `LYNX_REALISTIC` to use a different location. The manual winter workflow reads only V1 and V3 from the last revision with those inputs. To recover a copy elsewhere, choose a new empty directory and run

```sh
archive="${LYNX_REALISTIC:-$HOME/git/lynx-realistic}"
lynx=crates/components/src/lynx
mkdir -p "$archive"
git archive a81e2e740488201fe04efe53042991f5196fda9e "$lynx/lynx.blend" "$lynx/lynx_v2.blend" "$lynx/lynx_v3.blend" "$lynx/lynx_v4.blend" "$lynx/lynx.bin" "$lynx/mod.rs" "$lynx/render.rs" "$lynx/export.py" | tar -xk --strip-components=4 -C "$archive"
```

The files in [winter](winter) build the fourth version in Blender 5.3.1. The starting scene supplies the original clips. The V3 project supplies the two packed reference photographs. The builder copies the source into Blender text blocks. You can work from the directory or edit the embedded blocks and use **Rebuild.py** from that file. Both paths require a fresh output filename.

```sh
lynx=crates/components/src/lynx
out=target/lynx/taiga
mkdir -p "$out"
blender -b "$archive/lynx_v3.blend" --python-exit-code 1 -P "$lynx/winter/Rebuild.py" -- "$archive/lynx.blend" "$out/winter.blend"
blender -b "$out/winter.blend" --python-exit-code 1 --python-text Checks.py
blender -b "$out/winter.blend" --python-exit-code 1 --python-text Study.py -- "$out" neutral .68 18 standing profile face shoulder
```

**Checks.py** checks skin deformation and foot clearance across 595 frames, plus surface bindings on both curve layers in nine poses. **Study.py** accepts `clay`, `silhouette`, `neutral` and `snow`. For the reference cameras use `01_walk`, `02_rest`, `03_leap`, `04_seated`, `05_swat` and `06_reach`. The corresponding portraits are `face_1` through `face_6`. To compare V3 with the same cameras and exposure use `-P "$lynx/winter/Study.py"` on each project.

The manual **Lynx studio** workflow builds the scene in a temporary directory. Choose **portraits** for all six views and their head details under studio lights, **daylight** to see the same animal in snow and **comparison** for matching V3 and V4 images. Full quality uses the reference dimensions for the six compositions. **Start here** in the Blender Text Editor lists the clip ranges, rig controls and coat settings.

The scene opens at frame 384 with the seated animal. Use **turns** for 18 additional full-body views and a copy of the rebuilt scene. The following names also work with **Study.py**.

| Pose | Camera views |
| --- | --- |
| Standing | `standing`, `front`, `back` |
| Mid-stride | `profile`, `reverse`, `rear_walk` |
| Rest | `side_rest`, `reverse_rest`, `rear_rest` |
| Seated | `side_sit`, `rear_sit`, `chest` |
| Leap | `reverse_leap`, `approach` |
| Low swat | `reverse_swat`, `rear_swat` |
| High swat | `side_reach`, `reverse_reach` |

V4 uses a continuous body. The `Muscle and skin` bone collection shapes the scapulae, throat, elbows and haunches. In **Follicle orientation**, the distances from shoulders and hips to the paws drive changes in the tissue around bent joints. Each hair guide stores a triangle and three barycentric weights. The guide follows the deformed surface and the comb direction follows nearby vertices. **Winter guards** and **Winter undercoat** control the number of strands per guide independently for the viewport and final renders.

The `vibrissa_L` and `vibrissa_R` bones move the tips of the whiskers. Their roots stay bound to the head. **Eyes** holds the recessed irises. **Corneal film** catches the reflections. In **Kinematics.py**, `Lfroll`, `Lhroll`, `Rfroll` and `Rhroll` turn each paw about its long axis. The order of the keys in this file matches the columns in **Poses.py**.

**GroomTargets.py** contains smooth adjustments fitted across the six snowy views. Each row gives the center and radii of a region on the undeformed animal in millimeters, then corrections for direction, brightness and the fraction of dark tips. The fields mirror across the spine. They are evaluated when building the groom, so the color and direction of each follicle follow the skin through the action.

In **Charcoal and silver**, open **Winter silver • controls**. **Strength** at zero gives the neutral coat. **Eligible fraction** selects stable guard hairs. **Tension gain** biases the reflection toward stretched skin. **Roughness** changes the angular response and **Plum** and **Violet** set the two endpoint colors. The reflected tint uses the direction of the hair and the viewer. Cycles mixes a reflection lobe into the neutral hair shader. Material Preview uses a lighter approximation.

Choose **reflections** to render each sample twice, first with strength zero and then with the saved strength. The **orbit** and **key** tests change just one angle at a time at frame 109. **Stride** holds the camera and lights fixed for frames 105 through 113 and repeats 109 at the end. The samples share a seed, exposure and color transform.

## V4 runtime data

Choose **runtime** in the manual workflow to rebuild and check the scene, then download the `lynx-runtime` artifact. It contains the project and the matching LYX5 binary. To bake an edited project, run this command from the repository root.

```sh
lynx=crates/components/src/lynx
blender -b "$archive/lynx_v4.blend" --python-exit-code 1 -P "$lynx/winter/Bake.py" -- target/lynx/edited.bin
```

The exporter keeps the joint transforms for every frame. It transfers the hair guides onto a simplified body and samples its deformed surface. It omits intermediate mesh samples only when interpolation stays within 0.81 mm of the sampled positions, before coordinate quantization. The six reference frames and the endpoints of each action are always kept. Use `--study` only for local inspection of the reference poses.

```sh
for test in orbit key stride
do
    blender -b "$out/winter.blend" --python-exit-code 1 --python-text Optics.py -- "$out" "$test" .68 18
done
```

## Editing Winter Silver

Open `lynx_v3.blend` in Blender 5.3. The original `lynx.blend` is the V1 source and `lynx_v2.blend` retains the previous design. V3 opens on the walk at frame 109. The armature uses metres, Z up and −Y forward. Toggle overlays to see the rig. In the Nonlinear Animation editor, select a strip in **Silver • motion** and press Tab to edit the action. The seven V1 actions remain in the file under **Original •**.

| Start | Action | Review frame |
| --- | --- | --- |
| 1 | Idle | 8 |
| 73 | Walk | 109 |
| 145 | Ground swat | 156 |
| 169 | Jump | 185 |
| 201 | Lie down | 226 |
| 237 | Rest | 250 |
| 309 | Get up | 335 |
| 345 | Seated | 384 |
| 407 | High swat | 429 |

Use **Portrait** for the walk and **Full motion** to frame the entire sequence. Material Preview draws lightweight skinned locks. Render with F12 in Cycles to see the strand groom and the directional sheen. V3 uses two packed user references. **Winter reference** supplies the facial luminance mask, and **Winter fleece** supplies a small sample of flank texture. The face and body use neutral values only. The snow study samples a separate area of distant trees from the second image. All body parts, the coat, the foreground branches and the snow are 3D.

## Groom and reflection

Each triangle in **Guard hairs** carries an axis, a width, neutral guard and down colors, and the **Coal** mask. Keep its root attached to the body and maintain its skin weights when editing. The **Groom** collection contains two render-only curve objects. In their Geometry Nodes modifiers, **Winter undercoat** has Density 4 and **Winter guards** has Guards per guide 2. Both follow the same 128,298 guides. Lowering density reduces render work. Keep the two curve objects separate so each gets its own Cycles material.

In the Shader Editor choose **Silver guard hairs**, select **Winter silver • controls** and press Tab. The group is also available in the groom preview material.

| Control | Saved setting | Effect |
| --- | --- | --- |
| Strength | 0.308 | Controls the mix at the outer shaft. Zero keeps only the neutral hair shader. |
| Eligible fraction | 0.253 | Selects a stable subset of the dark guards. |
| Roughness | 0.073 | Broadens the reflection along the strand as it increases. |
| Plum and Violet | Two RGB nodes | Tint two reflection lobes with different angular offsets. |

The shader uses the native strand tangent. Curves Info supplies the per-strand variation and root-to-tip coordinate. Light direction and view direction change the reflection. The **Primary reflection** node keeps the tint out of indirect illumination. This is a two-lobe approximation of structural color.

## Exporting the archived V3 model

Save V3 and run these commands from the repository root.

```sh
lynx=crates/components/src/lynx
blender -b "$archive/lynx_v3.blend" --python-exit-code 1 -P "$lynx/export.py" -- "$archive/lynx.bin"
```

Keep the V3 playback file with the archived scene. The exporter reads all nine timeline markers, sampled joint transforms, the skinned guides, the mask and the five reflection settings. The archived V3 renderer draws one stroke per guide and blends its guard and down colors during export. A perspective camera follows the jump and eases back for the ground strike. The light is fixed in world space. It approximates the two reflections at eligible tips using the deformed strand direction and the light-view half vector. The stream stops drawing while hidden and can redraw a paused frame from a different angle.

## Rebuilding and checking the model

The Blender Text Editor contains **Common.py**, **Volume.py**, **Performance.py**, **Winter.py** and **Studio.py**. **Rebuild.py** runs those stages in a background session. It starts from V1, uses both packed references and requires an unused output path. Direct edits to V3 survive saving and exporting. To reproduce additional edits from V1, make those changes in the corresponding embedded stage too.

```sh
lynx=crates/components/src/lynx
output=target/lynx/review-v3
mkdir -p "$output"
blender -b "$archive/lynx_v3.blend" --python-exit-code 1 --python-text Rebuild.py -- "$archive/lynx.blend" "$output/rebuilt.blend"
blender -b "$archive/lynx_v3.blend" --python-exit-code 1 --python-text Study.py -- "$output" snow 1 14 standing walking resting shoulder
blender -b "$archive/lynx_v3.blend" --python-exit-code 1 --python-text Study.py -- "$output" snow 1 32 trail
for test in orbit key stride
do
    blender -b "$archive/lynx_v3.blend" --python-exit-code 1 --python-text Tests.py -- "$output" "$test"
done
```

**Study.py** accepts an output directory, lighting setup, resolution multiplier, samples per pixel and a list of views. The setups are `clay`, `sil`, `neutral` and `snow`. The views are `standing`, `walking`, `resting`, `side_rest`, `seated`, `leap`, `swat`, `reach`, `face` and `shoulder`. Use `snow` with `trail` for a 1536 × 1024 walking portrait. The snow ground is generated for the selected pose. **Tests.py** supports `orbit`, `key` and `stride`. The first two include paired zero-strength images at the start, middle and end. Stride repeats the middle frame for a stability check.

## Interaction with the workspace

The clips play in place. To move through a room, drive the root from world navigation with a quadruped footprint and match the walk rate to the distance traveled. A physical paw strike would need a swept collider for the striking forepaw around the Strike marker and an impulse on the contacted body. The jump action has Takeoff and Landing markers. The Sand currently sends no impulses or movement commands to other items.
