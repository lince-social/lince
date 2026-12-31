# Geist

Teach a pendulum to settle, then find out whether the controller you trained can beat the rule it learned from.

Open **Sand store**, search for **Geist.sandbox** and choose the **copy with a plus** icon beside **Geist**. You can also choose **Review a workspace folder** and select this directory. Leave edit mode to use the controls. The field guide and editable notebook sit to the right of the studio.

Every experiment uses simulated inputs. Opening the workspace starts no trial and requires no network connection, model service or hardware.

![The learned controller and the rule running the same 45° test in Lince](Preview.png)

## First swing

1. Choose **Try rule**. Play the trace, or stop on a sample and switch between **Controller** and **Ordinary**. The rule uses angle in radians for `x0` and angular velocity in radians per second for `x1`. Its output is torque.
2. Choose **Record teacher**, then **Fit one epoch**. Try **Next epoch** and inspect **Training history**. **Save session** stores the examples, model and training progress together.
3. Choose **Test both** at 45°. Gold shows the learned controller. Blue shows your rule. **Against free swing** replaces the blue trace with ordinary motion from that same start. The higher score wins. Record both scores in the notebook.
4. Change **Starting angle (degrees)** to `-45` and repeat. Try changing just the written rule and pressing **Test both** again. The test leaves the training start unchanged. **Try rule** and **Record teacher** replace the current model, so save your training first.
5. The learned controller is initially selected. Use **Swap models** if you prefer the rule. **Preview controller** shows how the model drives the simulated hinge. **Keep controller** stores this mapping. **Reopen controller** loads the latest pick and **Undo controller** reverses the keep. **Compare controller** checks your current selection at the original training start.
6. To provoke a failure, set the starting angle to `180`. The test should reject the angle without changing your trained model. Choose **Reset lesson** for a fresh pendulum or **Restore session** to continue from your last save.

Playback advances through recorded samples. Use the time in the caption for measurements. Scroll the results column to reach the view controls below a long report.

## Five more experiments

| Tab | Try this | Watch for |
| --- | --- | --- |
| [Chair](previews/chair.png) | Choose **Push chair**, then select tile or timber and 20 N or 30 N. Use **Next result** to cycle through the designs. | Compare peak tilt and slip with **Assistance withdrawn**. See which repairs still work under a stronger push. |
| [Clock](previews/clock.png) | **Run clock** compares a moving frame with a calibrated clock. Then choose **Compare gusts** and switch between reference, [reversed](previews/wind.png) and shifted wind. | **Next result** changes the design under the same gust. Compare angle, work and interventions. **Fit gains** runs a separate controller fitting study. |
| [Tank](previews/tank.png) | **Run tank** compares waiting, pumping immediately and reconsidering at 60 seconds. Switch between rain and no rain. | From left to right the tanks show reconsidering, pumping immediately and waiting. With rain, reconsidering saves a 2 L pump cycle. Without rain, waiting leaves the tank 2 L short. |
| [Bell](previews/bell.png) | Choose **Plan bell** and play the strike. Inspect **Late start outcome**. | The simulator checks the pushes. Watch clearance from the blue neighbor. With only 20 ms left the planner should abstain. |
| [Room](previews/room.png) | Choose **Welcome visitor**, then try **Shy**, **Synchronize** or **Four flashes**. | Switch to **Ordinary room** at the same sample to find the first difference in the pendulums or the light. |

For example, in the [30 N tile trial](previews/chair.png), the original chair slipped 82.7 mm. The repaired chair with a 46 cm stance stayed in place. The counterforce also prevented slip. Switch to **Assistance withdrawn** to see which solution still works without active control.

The five tabs share the latest trial in this studio. **Show evidence** pages through the measurements. **Keep result** saves the selected result, **Reopen result** retrieves it and **Undo Keep** reverses the save. **Discard trial** clears the current trial. Saved results and pendulum sessions belong to this placement. Another private copy starts fresh.

## Make another studio

The complete preset is in [Workspace.lingua](Workspace.lingua). Change `study` to `pendulum`, `chair`, `clock`, `tank`, `bell` or `room`. Set `angle` to an integer from −170 through 170 degrees. Import the edited folder again to test a new copy. You can also place **Geist studio** by itself from the Sand store.

The [workspace trail](../../trails/workspaces/Geist.lingua) covers proposals 24–28. The desktop checks cover [import and training](../../../crates/interface/cases/geist-workspace.case) and [reopening and undo](../../../crates/interface/cases/geist-workspace-reopen.case).
