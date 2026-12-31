# Workspaces

Open **Sand store**, search for **Showoff.sandbox**, choose the **copy with a plus** icon beside **Showoff** and leave edit mode. Start with the dark porch light. Try the first action at each stop, then choose **Next stop**. The first visit should fail. The last one should light the porch.

[![The visitor passes the sensor after the lamp repair](Showoff.sandbox/previews/visitor.png)](Showoff.sandbox/README.md)

**Take over** remembers your stop. Use **Index** to find a different one, or choose **Load earlier steps** to start from a worked example. **Resume tour** goes back to the stop you saved. Use the **copy with a plus** icon at a stop to save a specialist workspace for a longer experiment. **Laboratory → Showoff workspace** also includes this tour and the original playground.

## Choose a longer experiment

| Workspace | First experiment | Try changing one more thing |
| --- | --- | --- |
| [Scale](Scale.sandbox/README.md) | Fly from the observable Universe to the millimetre inlay. | Save the view, visit the Sun and find your way back. |
| [Geist](Geist.sandbox/README.md) | Train a pendulum controller from a demonstration. | Compare the learner, the rule and a free swing at the same angle. |
| [Ailuros](Ailuros.sandbox/README.md) | Find the open return in a sensor-controlled lamp. | Remove the power or pass the faulty board to a second builder. |
| [Village](Village.sandbox/README.md) | Widen a 600 mm entrance for a 760 mm visitor. | Move the opening and approach from the old position. |
| [Matter](Matter.sandbox/README.md) | Pin a beam result and rotate its crystal. | Repeat with an isotropic sample at the same load. |
| [Motion](Motion.sandbox/README.md) | Find the first paw to land during a jump. | Move the log, bookmark the collision and replay it. |
| [Studio](Studio.sandbox/README.md) | Bind a switch and give two copies independent lamp targets. | Test a recorded Fiote change with and without access. |
| [Desk](Desk.sandbox/README.md) | Give a task a repair identity and watch the Protein result. | Complete the visit and replay the same event the next day. |
| [Commons](Commons.sandbox/README.md) | Delay a ship and trace the idle factory shift back to a missing part. | Buy 40 or 80 boards locally, halve testing capacity and trace lamp L057. |

## Open an example

Press **Alt + E** to open the edit panel and choose **Sand store**. **Sands** and **Workspaces** both start expanded. Scroll down or collapse **Sands** to reach the workspaces. The filter stays at the top.

The **eye** next to a workspace name opens an interactive temporary visit. Closing it discards the layout. File and Record edits can still persist. Choose **Keep workspace** under **Workspaces** to save it. The **copy with a plus** icon adds a private copy to your workspace list and opens it.

## Keep a private version

To start from a folder, use **Sync Castle → Review a workspace folder** and select a single `.sandbox` directory. To change how an example starts, copy the folder, edit its `Workspace.lingua` and review the new folder. Importing assigns new canvas identities. The private copy holds the working state. The guide and pictures are for reference.

The seven Practice bench examples each include a guide and a separate editable notebook. **Undo** and **Redo** step through bench edits within the session. **Reset** restores the bench’s starting inputs. It leaves your notebook and other canvas items intact. Reopen the workspace to return to the current exercise and page.

## Change the starting conditions

For a new exercise, replace the `inputs` line under `config` in your copy of the corresponding definition. These alternatives use the same controls and change what **Reset** returns to. Keep the surrounding quotes and escaped inner quotes.

| Definition | Replacement line | What to check |
| --- | --- | --- |
| [Village](Village.sandbox/Workspace.lingua) | `inputs "{\"wide\":true,\"offset\":6}"` | The wide opening is off centre. Line up before walking. |
| [Matter](Matter.sandbox/Workspace.lingua) | `inputs "{\"angle\":45,\"heavy\":true}"` | Start at 45° under 20 N. Pin this result and compare the original axis. |
| [Motion](Motion.sandbox/Workspace.lingua) | `inputs "{\"frame\":0,\"mark\":30,\"muted\":true}"` | Start silently at the beginning and jump to the apex bookmark. |
| [Studio](Studio.sandbox/Workspace.lingua) | `inputs "{\"bound\":true,\"title\":\"Gate\"}"` | Start with a bound switch and make two copies. |
| [Desk](Desk.sandbox/Workspace.lingua) | `inputs "{\"task\":{\"repair\":true}}"` | Start with one open repair and new local identities. |
| [Commons](Commons.sandbox/Workspace.lingua) | `inputs "{\"day\":6,\"delay\":true,\"serial\":57}"` | Start at the missed shift and work backwards to the ship. |
| [Showoff](Showoff.sandbox/Workspace.lingua) | `inputs "{\"stop\":7,\"quiet\":true}"` | Start at Motion. Try **Replay visit**, then **Load earlier steps** and replay. |

The examples use local data. The industrial order, devices, camera traces, recorded assistant suggestions and repair receipts are exercises. They require no paid service, trading partner or attached hardware. Castles opened separately may have their own setup.

See the [workspace plan](../../trash/workspaces.md) for the source workflows, original sketches and work still open. Lince collects the bundled definitions from this directory at [build time](../../crates/interface/build.rs).

## Check a desktop build

From the repository root, run the [desktop checks](../../crates/interface/verification/workspaces/verify.py) with a binary built from the revision you want to test.

```sh
nix develop .#interface -c python3 crates/interface/verification/workspaces/verify.py target/debug/lince
```

The runner creates a scratch home and writes its report, driver log, screenshots and generated cases under `target/workspace-checks.*`. It runs 35 checks.

- Scroll the store, toggle both sections and check preview and add for all ten activities. Find the original Square again.
- Import each preset and use it. Relaunch Lince and check the saved result.
- Import each preset twice. Change one copy and switch between them. On the seven Practice benches, also undo, redo and reset the second copy.
- Find Commons through the Showoff index at 1280 × 800. Check the preview and add buttons at all nine specialist stops in Laboratory.
- Import Commons from Showoff. Delay the ship, return to the tour, replay its receipt and restart Lince. Reset Showoff and check the ship is still late in Commons.

To check folder portability, copy a `.sandbox` directory to a temporary location and import it through **Sync Castle**. Make an edit, move the temporary folder away and relaunch Lince. The private copy should retain the edit.
