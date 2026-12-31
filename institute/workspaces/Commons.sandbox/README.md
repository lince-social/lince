# Commons

Can a factory in Canoas deliver 120 streetlights to Porto Alegre by day 12? Delay one ship, make a purchasing decision and follow the consequences to a single lamp.

In **Sand store**, search for **Commons.sandbox** and choose the **copy with a plus** icon beside **Commons**. To import the directory, choose **Sync Castle → Review a workspace folder**. Leave edit mode to use the bench.

![Commons in Lince](Preview.png)

## Start with the ocean freight

1. Choose **Delay 8 days → Why 40?**. The first two shifts use the 40 inspected B40 boards. Day 6 starts with an empty board bin. Eighty housings, eighty lenses and 160 m of cable are waiting. [Inspect the plant](previews/plant.png).
2. On **Offers**, return to day 1. Choose **Buy 40**, then **Buy 80**. Each choice replaces the previous branch. It keeps the prepaid TW80 shipment. [Compare plans](previews/offers.png).
3. In **Factory**, halve the test rack. Even the full replacement plan now delivers only 80 on time. Undo to restore throughput. Try moving the Curitiba release to day 9 to get 100 on time instead.
4. In **Lamp**, look up **L057**. With 80 local boards, it leaves on truck 3 on day 8. The city receives it on day 9. Flag its board lot. Only L041–L120 enter inspection. [Trace the controller](previews/lamp.png).

## Check the forecast

| Plan | By day 12 | Last receipt | Extra cost | Spare boards |
| --- | ---: | ---: | ---: | ---: |
| Original | 120 | 10 | R$0 | 0 |
| Delay and wait | 40 | 18 | R$0 | 0 |
| Buy 40 | 80 | 16 | R$2,600 | 40 |
| Buy 80 | 120 | 12 | R$5,200 | 80 |

Each shift starts with releases, makes complete kits and sends the truck before close. Two workers can make 24 lamps. The rack and truck each handle 20. No work accumulates between stations. Every unit needs a B43 driver, one LED module, one housing, one lens and two metres of cable. The same circuit check as [Ailuros](../Ailuros.sandbox/README.md) rejects a driver with the wrong pin assignment.

## Rehearse a receipt

Open **Receipts → Dispatch 20 → Disconnect city → Accept 18 · hold 2**. Reconnect and replay the receipt twice. The city still needs 102. Release the two held units to get 100. [Compare both views](previews/receipt.png).

**People** models role visibility. Switch from buyer to carrier and check the private price disappears. The two Cells, transactions and role views run locally inside the exercise. The forecast stays separate from confirmed receipts. The routes, terms and prices are fictional. Nothing is sent to a trading partner or charged to an account.

## Keep experimenting

**Undo** and **Redo** apply to bench edits in this session. **Reset** restores this example’s starting inputs. The notebook and any Castles you added stay separate. The current page and settings travel with your saved workspace.

Open [Workspace.lingua](Workspace.lingua) to change the initial inputs or the notebook. The [desktop case](../../../crates/interface/cases/commons-workspace.case) exercises this preset from the Store.
