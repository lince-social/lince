# Threads, calendar and ontology

- [ ] Refresh a call’s participant list when someone joins or leaves without writing a Record. Check both ends of the call while the thread stays open.
- [ ] Let Ctrl+V in the message composer attach a clipboard image using the same validation as **Paste image**. Keep ordinary text paste working and show why an invalid or oversized image was refused.
- [ ] Limit refreshes of visible threads, suggestions, assertions and ontology lists to changes that can affect their results. Test unrelated writes, new matches and rows leaving the result.
- [ ] Sort assertions by exact quantity in the backend and return the chosen assertion as a row field. Verify that editing one quantity moves only the affected row.
- [ ] Check knowledge imports, save previews, updates and forks against real Cell replies, including a malformed pasted package and a missing item.
- [ ] Run `measure_a_send_and_a_date_move_end_to_end` in an optimized build. Measure how long a sent message takes to appear and how long a date edit takes to move a calendar entry.
