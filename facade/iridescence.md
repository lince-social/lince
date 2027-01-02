# Iridescence Generator for Xeno

Checked features are implemented in native Xeno. The acceptance checks at the end distinguish automated coverage from device tests that still need verification.

Open **My profile**, click the portrait and choose **Iridescence Generator**. A local Fiote has the same generator under its portrait. A patterned portrait on someone else's profile opens a draft for the viewer. **Copy** saves the original recipe and seed to the viewer's local preset library. Applying an edit only changes the viewer's appearance or the selected local Fiote.

**My lynx** opens the coat editor directly. Choose **Fit coat** to move the flattened outline over the square, then adjust its scale, rotation and offsets in the sidebar. The renderer evaluates the same field again at the coat coordinates, with up to 1024 samples along each axis. The eyes have their own color. The square and coat share one compute pass when both need new pixels. During a drag the lynx uses the cached square, then the coat gets a detailed render on release.

**Motion** and **Configuration → Advanced** expose the same two device preferences. Shared patterns advance at most one point per second and draw new targets at most once every three seconds. Slower choices are preserved. **High-detail GPU animation** lets a viewer spend more on intermediate frames without accelerating the underlying movement. Turning **Animate patterns** off freezes published appearances on this device.

Camera and video workflows use FFmpeg and FFprobe. Recordings and trimmed clips can be up to six seconds long. Uploaded pictures must fit the 2 MiB profile limit.

The [Xeno demo](xeno-demo.html) shows the profile and thread flows. Click your account picture to open your profile, then click the portrait and choose **Iridescence Generator**. To edit a local Fiote, open its profile from the thread participants or the organ, then choose **Iridescence Generator** on its portrait. In **Living patterns**, click Theo’s picture to open his profile, then his portrait and **Copy** to add his recipe to your presets. The cube in a thread opens the 3D lynx. The [standalone generator](icon-iridescent-demo.html) also shows the original People and generation history features.

## Profile customization

- [x] Give every new user a random, reproducible iridescent picture by default. Preview and shuffle it before creating the user. Allow later changes without changing the identity, name or conversation history.
- [x] Outside the profile, clicking a person’s name or photo opens their profile. Cover account, message, participant, thread list and organ links. Reserve picture actions for the portrait on the profile.
- [x] On your own portrait, offer **Camera**, **Choose file** and **Iridescence Generator**. Add **Copy** if a pattern is assigned. Let a viewer inspect another user's assigned pattern and copy its original parameters without changing the source. Keep library management in the editor.
- [x] Expose **Iridescence Generator** on editable Fiote portraits, including Fiotes with built-in avatars or uploaded pictures. Start from that Fiote’s pattern or a fresh draft. Support **Copy** on assigned patterns. Keep read-only actors read-only.
- [x] Preserve the selected Fiote through preview, preset loading and history navigation. Name the Fiote at confirmation and apply only to its picture. Preserve the signed-in user’s picture, lynx coat and other actors. Show the assigned static or live pattern in profiles and threads. Keep the assignment through unrelated actor edits and allow explicit replacement.
- [x] Keep the current picture until the owner confirms the replacement. Preview the circular crop before applying. Support cancelling, replacing a picture, and returning to a generated default.
- [x] Request camera access on demand. Take a still or record a silent looping GIF. Provide a timer, stop, review and retry. Release the camera on completion, cancel, device loss or navigation.
- [x] Pick still images, existing GIFs or video. Keep animated GIFs animated. For a video, let the user set and preview the start and end, trim the interval, convert it to a silent looping GIF, then review and accept it. Show duration, conversion progress and recoverable errors.
- [x] Handle camera denial, missing devices, unreadable files, unsupported codecs and failed conversions. Keep capture and source file data private until the user applies a picture.
- [x] Preserve the original People workflows on user records. Browse named people and their thumbnail gallery, see the count and current selection, move to the previous or next person with buttons or arrow keys, create or edit a user, shuffle a draft and assign a generated picture to a new user.
- [x] Support a large portrait, full square enlargement, eight-digit hexadecimal seed entry, individual palette choices, several icon sizes, shuffle and PNG export. Expose the relevant controls through the profile and generator.

## Page composition and destinations

- [x] Open the generator as its own Xeno page. Retain the previous profile or thread, unsent draft, scroll position and focus on return. Back and Escape dismiss the innermost preview or dialog first.
- [x] Keep navigation, preset library, save and apply actions accessible from the page header. Keep generation actions together at the top of the side panel. Allow **Colors**, **Motion** and **Weights** to collapse independently. Show timing controls only in live mode.
- [x] Use the main area for **Editor** and **Generations**. In the editor show the full square and interactive **3D lynx** in equally sized previews of the same frame. Reserve space for captions and actions above the previews and leave room between the previews and surrounding toolbars. Allow expanding either and returning to the pair. Show the circular thread-size sample alongside playback information.
- [x] Keep the seed, current motion, pause or resume and square export near the preview. On smaller displays retain access to all controls and both previews.
- [x] Let the user choose a static frame or live pattern and apply to the profile picture, the lynx body or both. Keep assignments independent after applying. Show the target, playback, seed, palette and locks before confirmation.
- [x] Use an editor draft separate from the applied appearance and saved presets. Saving a preset, playing a preview and applying a pattern are independent actions. Reflect a confirmed change in existing and new messages without recreating the thread.
- [x] Support keyboard, pointer and touch operation. Provide accessible names, visible focus, progress feedback, meaningful empty states and recovery from failed loads and saves.

## Pattern, seed and color

- [x] Generate an opaque square with artwork and lighting extending through the corners. Crop the same image to a circle at avatar display time. Show 64, 40, 28 and 20 pixel previews. Export the complete 1024 × 1024 PNG, including the displayed live frame.
- [x] Recreate the same pattern from its generator version, seed, fractional drift, ordered palette and signed weights. Preserve appearance across reload, preset copy, preview size, different viewers and supported renderers.
- [x] Draw each property’s random strength from the seed. Combine its signed weight, random draw and local wave variation into one continuous field. Let properties affect one another at every pixel, without categories or separate threshold-triggered layers.
- [x] Make pigment, mixing, refraction, bend, flow, fine structure and light interact spatially. A single highlight can change width, curve, pick up nearby color and develop iridescence along its path. Keep both blended patches and fine, distinct threads of pigment in brushwork.
- [x] Support fresh random seeds, explicit seed entry, shuffle, and drift between neighboring seeds. Preserve the seed and drift when changing a weight or restoring a frame. Show the effective seed during playback.
- [x] Offer random color sets, individually picked fixed swatches and theme-sourced palettes. Preview a theme change and allow choosing individual source colors without duplicate choices. Preserve the resolved colors when copying a pattern across devices.
- [x] Allow one through eight ordered colors and Auto for a random count per photo. Changing count keeps existing swatches where possible. Fixing a palette captures its actual count. Shuffle colors separately from the seed. Expose one influence slider per active swatch and show Duotone only for palettes with at least two colors.

## Generation, history and inspection

- [x] Start with five photos per batch. Provide a count field, increment and decrement, Enter to generate, explicit Generate and a per-batch Stop action. Support larger batches.
- [x] Stream finished photos into their positions individually as they become ready. Keep unfinished positions free of partial images. Show ready and total counts, numbered batches, summaries of changed settings, palette indicators and newest batches first.
- [x] Make **Randomize** a toggle. Turning it on affects the next Generate, Loop batch or New seed. Randomize eligible weights, including filtered ones, and keep locks fixed. With it off, retain the chosen weights. **Keep seeds** reuses seeds and palettes across randomized batches.
- [x] Provide continuous Loop, stop, Escape and a speed control. Support immediate restart or delays of 0.25, 0.5, 1, 2, 5, 10 and 30 seconds after a batch completes. Retime the running loop. Suspend it when hidden, inspecting a picture or browsing earlier generations.
- [x] Store a reusable snapshot of settings with each batch and each photo’s actual seed and palette. Expand batch settings, reuse them for new draws, or edit an older batch while retaining its original and provenance. Make the editing state and return to current settings clear.
- [x] Give **Editor** its own Undo and Redo buttons with keyboard shortcuts. Keep the history when visiting **Generations** without mixing in batch history. Clear the editor history when leaving the draft. A new edit after Undo clears Redo.
- [x] Record one change per slider gesture, double-click reset, color choice or other deliberate edit. Include weights, ranges, locks, seed, palette, theme, randomization, motion settings, resets and loading another pattern. Leave navigation, searches, preview controls and automatic ticks out of the history. Restore the exact frame paused, including fractional seed drift and queued targets.
- [x] Support undo, redo, keyboard shortcuts, resetting settings, and cancelling a drag. Keep the generation list, undo history and temporary previews in memory. Only explicit presets and applied appearances survive the session.
- [x] Open a ready photo to see batch, index, seed, palette, small profile crops and full-size view. Navigate within a batch by buttons or arrows. Allow using just its colors or its settings and colors, opening the exact photo paused for live editing, saving or applying it, and exporting it.
- [x] Expand wave strengths into an inspection table showing each property, input weight, random draw, base strength and local strength. Include signed meters, values near zero and values above 100. Keep individual property help accessible here.
- [x] Probe any point of the square, including all four corners. Track pointer, drag, touch and arrow keys, with larger steps using Shift. Show a marker, rendered pixel color and each pigment’s local share before lighting. Update local strengths and shares as the sample moves.

## Weight controls and temporary caching

- [x] Provide all 91 signed controls listed below. Each has a label above a wide slider, editable number, help, lock and indicator for suppression, neutral or boost. Support integer values from −100 to +100, with zero neutral. Double-click resets to zero or the nearest allowed endpoint.
- [x] Give each weight an editable inclusive minimum and maximum. Show custom limits beside the property. Start at −100 and +100. Allow equal limits for a fixed value, reject reversed or invalid limits and offer a full-range reset. Clamp the current value and cancel pending moves for that weight when the range changes.
- [x] Apply the same limits to numeric entry, pointer and keyboard control, Randomize, Loop, live playback and held-slider caching. Scale the whole track to the allowed interval. Keep locks independent of limits. Preserve limits through generation history, undo, redo, presets, Copy and applied patterns.
- [x] Allow each slider group to expand or collapse independently. Filter by group and search terms, update the active count for the palette and provide a no-results state. Open matching groups during filtering and restore the prior layout when filters clear. Preserve hidden weights and locks. Keep Brushwork last.
- [x] Offer help on hover, focus or tap, with a pinnable comparison at −100, 0 and +100 using the same seed and colors. Describe the visual effect of negative and positive values. Allow dismissal with Escape or outside interaction.
- [x] Lock individual values against randomization and live changes. Allow deliberate manual edits. Preserve locks in presets, show the number locked, and handle all eligible weights being locked.
- [x] On pointer press or keyboard adjustment begin preparing every integer position in the selected range (201 by default) for the photos being edited at full display resolution. Begin at the current value and alternate outward in both directions. Reprioritize around the moving thumb and skip values outside the range.
- [x] Mark every ready value on the slider and report progress. Reuse ready frames immediately. Prioritize the current value when missing and refine temporary low-resolution feedback as soon as possible. Do the same for the large live preview and the lynx.
- [x] Treat one drag as one edit. Update the same photos as it moves. On release retain the selected result, release temporary frames and stop unneeded work. Never append an extra generation on release. Escape or cancellation restores the prior state and frees the temporary cache.

## Slow playback and viewer preferences

- [x] Give live mode the main preview area. Start a selected picture or loaded preset paused on its exact frame. Play, pause, resume and start a new seed without adding batches. Allow manual edits while paused.
- [x] Distinguish the time between ticks from the time between draws. Default to a **1,000 ms tick** and a **3,000 ms draw interval**. Keep both adjustable in the editor. Use slow playback for applied avatars and coats.
- [x] At each draw give each eligible idle slider a 1% independent chance of a new movement. Pick a direction and a random integer distance of 1 through Max move. Default to 10 and allow 1–200. Draw inward at an endpoint, cap the distance at the nearest limit in that direction and skip fixed ranges. A draw can leave everything unchanged.
- [x] Advance every queued weight one point toward its own target on each tick. Support many simultaneous moves. Finish each independently, then let it participate in later draws. Avoid stacking conflicting moves on one weight.
- [x] Let the queue clock control the rate of change independently of rendering. Interpolate all moving weights together, within their individual limits. Many small ticks can advance in a single update. Never create a full image for every tick or monitor refresh.
- [x] Render a limited number of intermediate frames from the actual weights and seed drift. Use the compositor to interpolate between them. Keep small, slow portraits on a lower frame budget than the editor and 3D view. Limit in-flight rendering, adapt preview resolution and cadence to measured cost, and return to full detail on pause or export.
- [x] Show current and target values and how many are moving. Pause preserves pending moves, changing tick length preserves targets, and lowering Max move caps remaining distances. Locking, editing or hiding an inapplicable color cancels its move. Changing seed clears pending moves.
- [x] Drift the seed continuously and slowly alongside weight changes, with a neighboring seed reached in about four minutes. Keep the underlying recipe unchanged while it plays. A static selection freezes the chosen frame, including drift.
- [x] Show the live picture in profiles, the signed-in account, thread lists, participants and messages. Repeated instances of the same appearance share the same frame. Keep the icon crop fixed while the pattern evolves.
- [x] Add **Animate patterns** under Xeno configuration for this viewer and device. Respect the device’s reduced motion preference as an initial setting. Disabling automatic motion shows each live recipe’s stable starting frame everywhere, including other people and lynxes. Keep the stored mode unchanged and preserve explicit editing and playback tests.

## 3D lynx

- [x] Open the user’s lynx from the thread, profile and generator. Show the current or draft pattern on the actual model in a 3D scene. Preview the same preset on a profile and coat before applying.
- [x] Cover the body, head, ears, limbs and tail. Exclude both eyes from the coat texture and all pattern motion. Keep the pattern attached to the surface when the viewer rotates, zooms or the lynx changes pose and moves through its world.
- [x] Let the user pick a single color for both eyes in **My lynx** and beside their own 3D editor preview. Preview changes immediately. Save direct changes on the lynx, support undo and redo for editor changes and commit those only when applying to the lynx. Keep eye color independent of profile pictures, Fiotes, pattern presets and randomization, and restore it when reopening the lynx.
- [x] Preserve lighting, depth, silhouettes and surface detail. Support drag and keyboard rotation, zoom, reset, seated and reclining poses. Update the coat during slider changes, seed edits, palette edits, preset loading and live playback.
- [x] Reuse the projected surface, texture coordinates and lighting while the pose and camera are fixed. Update only visible coat pixels as the pattern changes. Recompute the mapping after rotating, zooming, changing pose or resizing the texture.
- [x] Keep the live material running on the assigned lynx in its world without the editor open. Allow saving or editing its current preset independently from the profile picture.

## Presets and record extensions

- [x] Offer a named, device-local preset library from the generator. List compatible saved alternatives with regenerated thumbnails, names, playback, seeds, palette counts and lock counts. Keep them after reload.
- [x] Represent each preset as a versioned text extension of the signed-in user's record. Give each entry a stable identifier. Discover local alternatives by schema. Native Xeno stores each recipe under `lince.social.iridescence.v1.preset.<id>` and the viewer preferences under `lince.social.iridescence.v1`. The active appearance uses `lince.iridescence.v1`.
- [x] Carry the generator version, unsigned seed, fractional seed position, ordered resolved swatches and count, complete signed weights, per-weight limits, locked field identifiers, static or live mode, maximum move, tick time and draw interval. Preserve all inputs needed to reconstruct the frame. Keep editor history, rendered pixels, animation frames and private profile fields out of the preset.
- [x] Keep saved recipes independent of the applied appearance and editor draft. Support creation, loading, renaming and updating a preset in place. Restore exact values, ranges and locks on load. Allow saving changes as a new preset. Give each entry an × action with confirmation and cancellation. Deletion leaves applied pictures and coats intact.
- [x] Make **Copy** append the complete recipe including seed to the viewer’s compatible record extensions in one action. Auto-name the copy and confirm the save. Do not require a clipboard, paste, naming dialog or image transfer. Leave the source actor’s record untouched. Only patterns support this action.
- [x] Publish only the active appearance recipe to authorized viewers of the profile or lynx. Personal libraries, private names, local settings and animation preferences stay local. Support applying a saved alternative without depending on its creator remaining available.
- [x] Validate schema, version, color syntax and count, seed, signed ranges, locks and timing. Explain invalid input, unavailable storage, unsupported versions and unavailable media. Preserve the current assignment on failure.

## Rendering and acceptance

- [x] Prefer GPU rendering. Keep a parallel CPU fallback with equivalent results, including when the GPU becomes unavailable. Show the active rendering backend in the editor.
- [x] Prioritize visible pictures, current slider values and active previews. Share identical work and bound image memory. Release unused textures, slider caches, stale jobs and camera sources. Stop automatic updates offscreen or in hidden windows. Resume without a burst of skipped moves.
- [x] Share live frames for repeated appearances of a recipe, including thread portraits. Size the render to its visible uses and wait longer between renders during seed-only drift. Release temporary frames when the last viewer disappears. Keep changing frames out of the still-image cache.
- [x] Compare the two renderers with the same recipe and motion queue. The release playback test also compares separate and combined square and coat passes. Check that expensive frames cannot accumulate in a render queue.
- [ ] Review motion on multiple physical displays under sustained load, including interruptions and changes to the device's reduced motion preference.
- [x] Check a known recipe across square preview, icon sizes, inspector, saved PNG, reopened preset and profile. Compare CPU and GPU colors and local readings, including opaque corners.
- [x] Check narrow, fixed, positive-only and negative-only intervals, including the preparation order, ready count, release and undo. Verify locked, unlocked and all-locked states, simultaneous opposite-direction moves across the full range, pause, retiming, cancel and re-entry. Verify that two independent viewers can choose different animation preferences for the same recipe.
- [x] Exercise synthetic stills, video trimming, looping GIFs, cancellation, preset copying, local reload, applying a pattern to either or both targets and deleting a saved alternative.
- [ ] Check a physical camera on each supported OS, including permission refusal, recording, stopping, unplugging the device and navigating away during capture.
- [x] Check the seated and reclining poses, eye color and geometry, camera movement, preserved drafts, actor editing and narrow and wide editor layouts.

## Complete control inventory

Each row is a separately editable and lockable field. Initial values are the generator defaults. The active palette determines which color controls are available. This inventory describes the pattern itself and leaves the application’s visual styling open.

### Pigment

| Property | Field | Initial | Effect |
| --- | --- | ---: | --- |
| Diffusion | `diffusion` | 12 | Lets pigment spread into neighboring colors. Negative values keep the colors apart, sharpening their boundaries. |
| Color 1 | `pigment1` | 0 | Gives swatch 1 more of the surface where it meets other pigments. Negative values let the other colors take over. |
| Color 2 | `pigment2` | 0 | Gives swatch 2 more of the surface where it meets other pigments. Negative values let the other colors take over. |
| Color 3 | `pigment3` | 0 | Gives swatch 3 more of the surface where it meets other pigments. Negative values let the other colors take over. |
| Color 4 | `pigment4` | 0 | Gives swatch 4 more of the surface where it meets other pigments. Negative values let the other colors take over. |
| Color 5 | `pigment5` | 0 | Gives swatch 5 more of the surface where it meets other pigments. Negative values let the other colors take over. |
| Color 6 | `pigment6` | 0 | Gives swatch 6 more of the surface where it meets other pigments. Negative values let the other colors take over. |
| Color 7 | `pigment7` | 0 | Gives swatch 7 more of the surface where it meets other pigments. Negative values let the other colors take over. |
| Color 8 | `pigment8` | 0 | Gives swatch 8 more of the surface where it meets other pigments. Negative values let the other colors take over. |
| Granules | `granules` | 0 | Separates pigment into tiny irregular grains. Negative values soften the fine color changes. |
| Pooling | `pooling` | 0 | Gathers dense pigment in the low folds. Negative values move it up onto the ridges. |

### Framing

| Property | Field | Initial | Effect |
| --- | --- | ---: | --- |
| Symmetry | `symmetry` | 18 | Makes opposite sides echo each other around a tilted axis. Negative values shear the two sides apart. |
| Rotation | `rotation` | 0 | Rotates the material clockwise about the center. Negative values turn it counterclockwise. |

### Flow

| Property | Field | Initial | Effect |
| --- | --- | ---: | --- |
| Twist | `twist` | 60 | Winds the center into a spiral. The seed sets its direction. Negative values resist swirling from nearby currents. |
| Ribbons | `ribbons` | 38 | Draws light into long, parallel strands. Negative values weaken bands, including those made by folded glass. |
| Turbulence | `turbulence` | 50 | Stirs irregular eddies into the flow. Negative values calm the currents that disturb color and light. |
| Bend | `curvature` | 66 | Bows the surface into broad folds. Negative values straighten the paths that other waves bend. |
| Ripples | `ripples` | 43 | Sends curved waves outward from a point. Negative values damp the small echoes around each crest. |
| Viscosity | `viscosity` | 21 | Thickens the flow so small currents slow down and stretch. Negative values release that drag and let eddies travel farther. |
| Braid | `braid` | 0 | Weaves crossing currents around one another. Negative values reverse which way they cross. |
| Whorls | `whorls` | 0 | Curls small neighborhoods of color into eddies. Negative values turn them the other way. |
| Drips | `drips` | 0 | Lets narrow rivulets of pigment sag downward. Negative values draw them upward. |
| Pinch | `pinch` | 0 | Pulls neighboring currents into a narrow waist. Negative values swell the waist outward. |
| Pleats | `pleats` | 0 | Folds the flow back on itself like pleated fabric. Negative values reverse the creases. |
| Scallops | `scallops` | 0 | Gives the halo a wavy, scalloped edge. Negative values reverse its peaks and troughs. |
| Fingers | `fingers` | 0 | Pushes long tongues of fluid through nearby colors. Negative values draw them back along the current. |
| Cross waves | `crossing` | 0 | Sends two sets of waves across each other to form a shifting lattice. Negative values invert the crests. |

### Surface

| Property | Field | Initial | Effect |
| --- | --- | ---: | --- |
| Detail | `detail` | 53 | Fits smaller marks into the same area. Negative values smooth fine texture while keeping broad shapes. |
| Cells | `cells` | 24 | Packs the surface into rounded pockets like soap bubbles. Negative values break up pockets formed by rings and ripples. |
| Facets | `facets` | 20 | Turns smooth slopes into flat crystal faces that catch different colors. Negative values soften angular transitions. |
| Fluting | `fluting` | 27 | Cuts parallel ridges into the glass. Negative values smooth out repeated stripes in its reflections. |
| Bubbles | `bubbles` | 0 | Raises small round blisters that bend the light at their rims. Negative values hollow them out. |
| Scrape | `scrape` | 0 | Skims peaks of paint into flat knife marks. Negative values scrape the low areas instead. |
| Frost | `frost` | 0 | Scatters highlights into cloudy, frosted patches. Negative values sharpen the transparent areas. |
| Hammered | `hammer` | 0 | Dimples the surface with broad, uneven metal-like dents. Negative values raise the dents into bumps. |
| Strata | `strata` | 0 | Cuts terraces into the material at regular depths. Negative values soften changes in depth. |
| Fibers | `fibers` | 0 | Pulls tiny uneven filaments through the surface. Negative values press them into the grain. |

### Optics

| Property | Field | Initial | Effect |
| --- | --- | ---: | --- |
| Iridescence | `dispersion` | 57 | Shifts color as the glass tilts. Negative values hold the hue steady across folds that would otherwise change color. |
| Refraction | `refraction` | 56 | Displaces light where it crosses a slope. Negative values keep colors and highlights closer to their original paths. |
| Polarization | `polarization` | 23 | Filters colors and glare according to the direction of each slope. Negative values reduce the effect of orientation on the light. |
| Prism | `prism` | 0 | Splits warm and cool colors along opposite sides of a fold. Negative values flip the color order. |
| Caustics | `caustics` | 0 | Focuses light into a network of shimmering lines like sunlight in water. Negative values darken the lines. |
| Echo rings | `echoes` | 0 | Repeats the halo in concentric bands. Negative values place shadows along the same bands. |
| Rays | `rays` | 0 | Fans irregular shafts of light out from the halo. Negative values turn the rays into shade. |
| Diffraction | `diffraction` | 0 | Draws closely spaced spectral bands through the film. Negative values reverse their color sequence. |
| Starburst | `starburst` | 0 | Concentrates light into a four-pointed star. Negative values cast a cross-shaped shadow. |
| Pearl | `pearl` | 0 | Gives grazed areas a soft pearly sheen. Negative values leave them matte and dense. |
| Flakes | `flakes` | 0 | Adds small, angled flashes of reflected color. Negative values leave dark flecks. |

### Lighting

| Property | Field | Initial | Effect |
| --- | --- | ---: | --- |
| Flare | `intensity` | 72 | Concentrates light into a streak. Negative values dim the hot core, even where other waves focus light. |
| Halo size | `radius` | 64 | Pushes the glowing rim away from its center. Negative values shrink the halo and weaken the ring. |
| Arcs | `loops` | 43 | Curls the bright rim into loops. Negative values open the loops and suppress repeated arcs in the flow. |
| Sparks | `dust` | 26 | Concentrates light where tiny ripples cross. Negative values soften the glints in textured areas. |
| Gloss | `gloss` | 62 | Brightens slopes that face the light. Negative values dull the reflections, giving the glass a matte finish. |
| Shadow | `shadow` | 29 | Darkens the side facing away from the light. Negative values fill in shadows, revealing color in the dimmer areas. |
| Bloom | `bloom` | 24 | Spreads the light of a bright edge farther into the surrounding glass. Negative values cut the glow back to a thin edge. |
| Exposure | `exposure` | 0 | Raises the amount of light across the image. Negative values dim it. |
| Contrast | `contrast` | 0 | Separates bright highlights from deep shadows. Negative values compress the tonal range. |
| Rim light | `rim` | 0 | Lights the edges of the photo. Negative values darken them. |
| Backlight | `backlight` | 0 | Makes light shine through from behind the material. Negative values put the center in shadow. |
| Light angle | `azimuth` | 0 | Swings the light source around the center. Negative values swing it back. |
| Softness | `softness` | 0 | Broadens sharp reflections into soft highlights. Negative values concentrate them into thin glints. |
| Vignette | `vignette` | 0 | Gradually darkens the corners around the bright center. Negative values lift the outer area. |
| Fill light | `fill` | 0 | Bounces light into the darkest pockets. Negative values deepen the shadows without dimming the highlights. |

### Color

| Property | Field | Initial | Effect |
| --- | --- | ---: | --- |
| Saturation | `saturation` | 98 | Brings out the palette colors. Move below zero to drain color from the whole surface, including its reflections. |
| Heat | `heat` | 14 | Favors warm pigments in the current and heats the highlights toward amber. Negative values take out warmth and favor cool blue light. |
| Hue | `hue` | 0 | Rotates the palette around the color wheel. Negative values rotate it the other way. |
| Tint | `tint` | 0 | Tilts the light toward green. Negative values tint it magenta. |
| Vibrance | `vibrance` | 0 | Brings out weak colors while protecting strong ones. Negative values mute the most vivid colors. |
| Split tone | `split` | 0 | Warms the highlights and cools the shadows. Negative values swap the two tints. |
| Ink depth | `ink` | 0 | Makes overlapping pigments absorb more light as they mix. Negative values make the mix luminous. |
| Posterize | `poster` | 0 | Groups neighboring tones into distinct color steps. Negative values draw tones closer to the midrange. |
| Duotone | `duotone` | 0 | Maps shadow and light to the first two swatches. Negative values use the last two swatches. |

### Shape

| Property | Field | Initial | Effect |
| --- | --- | ---: | --- |
| Kaleidoscope | `kaleidoscope` | 0 | Mirrors the pattern into six radial wedges. Negative values use three wider wedges. |
| Repeat | `repeat` | 0 | Folds the whole pattern into repeating tiles. Negative values repeat it along one axis. |
| Mosaic | `mosaic` | 0 | Snaps the pattern into broad square tiles with softened edges. Negative values use much smaller tiles. |
| Offset | `offset` | 0 | Shifts the halo off center while the surrounding flow stays in place. Negative values move it in the opposite direction. |
| Oval | `oval` | 0 | Stretches the glowing core into a long oval. Negative values stretch the perpendicular axis. |
| Squareness | `square` | 0 | Flattens the curved sides of the halo into a rounded square. Negative values pull it into a diamond. |
| Twin cores | `twins` | 0 | Splits the light into two adjoining cores. Negative values stack the cores along the other axis. |
| Spiral | `spiral` | 0 | Winds the bright contour into a spiral with several arms. Negative values wind them backward. |
| Spikes | `spikes` | 0 | Projects sharp points outward from the rim of the halo. Negative values cut notches inward. |

### Brushwork

| Property | Field | Initial | Effect |
| --- | --- | ---: | --- |
| Paintiness | `paintiness` | 0 | Drags colors and highlights into curved brushstrokes. Raise it to see individual bristle marks. Negative values smooth out the fine texture. |
| Marbling | `marbling` | 0 | Leaves fine threads of distinct colors beside patches of blended paint, even within one stroke. Negative values blend the pigments more evenly. |
| Width | `brushwidth` | 0 | Widens each brushstroke across the direction of travel. Negative values lay down narrow bands. |
| Length | `length` | 0 | Pulls the brush farther before it lifts. Negative values leave short dabs. |
| Slant | `slant` | 0 | Turns the brush clockwise across the surface. Negative values turn it the other way. |
| Splay | `splay` | 0 | Spreads the bristles as a stroke travels. Negative values gather them toward the tip. |
| Taper | `taper` | 0 | Pinches the ends of each stroke to a point. Negative values square off the ends. |
| Bristles | `bristles` | 0 | Packs fine comb marks into the brush. Negative values leave a few broad grooves. |
| Dry brush | `dryness` | 0 | Breaks the paint into skips and scratchy gaps. Negative values keep the brush loaded and wet. |
| Impasto | `impasto` | 0 | Builds thick ridges of paint that catch the light. Negative values flatten and press in the ridges. |
